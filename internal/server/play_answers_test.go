package server

import (
	"context"
	"errors"
	"net/http"
	"strings"
	"testing"
	"time"

	"yoru/internal/config"
	"yoru/internal/indexer"
	"yoru/internal/library"
	"yoru/internal/player"
	"yoru/internal/store"
	"yoru/internal/torrent"
)

type brokenPlayer struct{}

func (brokenPlayer) Play(context.Context, player.Options) error {
	return errors.New("mpv isn't installed")
}
func (brokenPlayer) Events() <-chan player.Event { return nil }
func (brokenPlayer) Stop()                       {}

func playable(t *testing.T, h *harness, idx indexer.Source, pl library.Player) {
	t.Helper()
	episodes := 12
	if _, err := h.store.ImportList(context.Background(), []store.Anime{{
		ID: 1, Romaji: "Tensei Shitara", Episodes: &episodes, Synonyms: "[]", Genres: "[]",
	}}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	finder := library.NewFinder(h.store, idx, quiet)
	h.server.playback = library.NewPlayback(h.store, finder, torrent.NewClient(fakeEngine(t).URL), pl, t.TempDir(), quiet)
}

func TestPlayWithoutSitesSaysWhatIsMissing(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	playable(t, h, nil, nil)
	code, out := h.call(t, "POST", "/api/play", `{"animeId":1,"episode":2}`)
	if code != http.StatusBadGateway || out["code"] != "no-sites" {
		t.Errorf("%d %v, want the code no-sites", code, out)
	}
}

func TestPlaySaysWhenAnEpisodeHasNotAired(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	playable(t, h, h.indexer, nil)
	next, at, status := 3, int(time.Now().Add(48*time.Hour).Unix()), "RELEASING"
	if _, err := h.store.ImportList(t.Context(), []store.Anime{{
		ID: 1, Romaji: "Tensei Shitara", Status: &status, NextEpisode: &next, NextAiringAt: &at, Synonyms: "[]", Genres: "[]",
	}}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	if code, out := h.call(t, "POST", "/api/play", `{"animeId":1,"episode":3}`); code != http.StatusBadGateway || out["unaired"] != true {
		t.Errorf("%d %v, want unaired", code, out)
	}
	if code, out := h.call(t, "POST", "/api/play", `{"animeId":1,"episode":2}`); code != http.StatusBadGateway || out["unaired"] != nil {
		t.Errorf("%d %v, want an aired episode without it", code, out)
	}
}

func TestBackToAutomaticLetsGoOfThePick(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	h.indexer.results = []indexer.Torrent{
		{Title: "[Best] Tensei Shitara - 02 [1080p].mkv", InfoHash: strings.Repeat("c", 40), Seeders: 100, Size: 1 << 30, Category: "1_2"},
		{Title: "[Other] Tensei Shitara - 02 [720p].mkv", InfoHash: strings.Repeat("d", 40), Seeders: 90, Size: 1 << 30, Category: "1_2"},
	}
	playable(t, h, h.indexer, nil)
	h.call(t, "POST", "/api/play", `{"animeId":1,"episode":2,"infoHash":"`+strings.Repeat("d", 40)+`"}`)
	if _, out := h.call(t, "POST", "/api/play", `{"animeId":1,"episode":2}`); out["infoHash"] != strings.Repeat("d", 40) || out["picked"] != true {
		t.Fatalf("%v, want the picked release, said to be picked", out)
	}
	for _, bad := range []string{"short", strings.Repeat("d", 40) + "&xs=http://192.168.1.1/page", strings.Repeat("g", 40)} {
		if code, _ := h.call(t, "POST", "/api/play", `{"animeId":1,"episode":2,"infoHash":"`+bad+`"}`); code != http.StatusBadRequest {
			t.Errorf("%q was played: %d", bad, code)
		}
	}
	if code, _ := h.call(t, "POST", "/api/play/automatic", `{"animeId":1}`); code != http.StatusBadRequest {
		t.Errorf("%d without an episode, want 400", code)
	}
	if code, out := h.call(t, "POST", "/api/play/automatic", `{"animeId":1,"episode":2}`); code != http.StatusOK {
		t.Fatalf("%d %v", code, out)
	}
	if _, out := h.call(t, "POST", "/api/play", `{"animeId":1,"episode":2}`); out["infoHash"] != strings.Repeat("c", 40) || out["picked"] != nil {
		t.Errorf("%v, want the automatic release", out)
	}
}

func TestPlaySaysWhenThePlayerDidNotStart(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	h.indexer.results = []indexer.Torrent{
		{Title: "[Erai-raws] Tensei Shitara - 02 [1080p].mkv", InfoHash: strings.Repeat("c", 40), Seeders: 100, Size: 1 << 30, Category: "1_2"},
	}
	playable(t, h, h.indexer, brokenPlayer{})
	code, out := h.call(t, "POST", "/api/play", `{"animeId":1,"episode":2,"external":true}`)
	if code != http.StatusBadGateway || out["code"] != "player-failed" || out["error"] != "mpv isn't installed" {
		t.Errorf("%d %v, want the code player-failed", code, out)
	}
}

func TestSeasonsSayWhichOnesAlert(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	ctx := t.Context()
	if _, err := h.store.ImportList(ctx, []store.Anime{{ID: 1, Romaji: "Bangumi"}, {ID: 2, Romaji: "Bangumi 2"}}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	if err := h.store.SaveRelations(ctx, []int{1}, []store.Relation{{AnimeID: 1, RelatedID: 2, Kind: "SEQUEL"}}); err != nil {
		t.Fatal(err)
	}
	if _, err := h.store.RebuildFranchisesFor(ctx, []int{1, 2}, map[int]string{1: "2020-01-01", 2: "2021-01-01"}); err != nil {
		t.Fatal(err)
	}
	if err := h.store.SetNotify(ctx, 2, true); err != nil {
		t.Fatal(err)
	}
	_, out := h.call(t, "GET", "/api/franchise?id=1", "")
	seasons, _ := out["seasons"].([]any)
	if len(seasons) != 2 {
		t.Fatalf("seasons = %v, want 2", out)
	}
	for i, want := range []bool{false, true} {
		if got, _ := seasons[i].(map[string]any)["alerts"].(bool); got != want {
			t.Errorf("season %d alerts = %v, want %v", i+1, got, want)
		}
	}
}
