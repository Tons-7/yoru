package server

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"yoru/internal/config"
	"yoru/internal/indexer"
	"yoru/internal/library"
	"yoru/internal/store"
	"yoru/internal/torrent"
)

func airingShow(t *testing.T, h *harness, next int, airs time.Time) {
	t.Helper()
	status, current, count, at := "RELEASING", "CURRENT", 12, int(airs.Unix())
	if _, err := h.store.ImportList(context.Background(),
		[]store.Anime{{ID: 7, Romaji: "Show", Status: &status, Episodes: &count, NextEpisode: &next, NextAiringAt: &at, Synonyms: "[]", Genres: "[]"}},
		[]store.Entry{{ID: 1, AnimeID: 7, Status: &current, Progress: 4}}, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
}

func playOne(h *harness, episode int) (int, map[string]any) {
	req := httptest.NewRequest("POST", "/api/play", strings.NewReader(fmt.Sprintf(`{"animeId":7,"episode":%d}`, episode)))
	req.RemoteAddr = "127.0.0.1:12345"
	req.Host = "127.0.0.1:4321"
	rec := httptest.NewRecorder()
	h.handler.ServeHTTP(rec, req)
	var body map[string]any
	json.NewDecoder(rec.Body).Decode(&body)
	return rec.Code, body
}

func TestTheLatestEpisodeWithoutAReleaseOffersToWaitForIt(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	airingShow(t, h, 6, time.Now().Add(6*24*time.Hour))
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	finder := library.NewFinder(h.store, h.indexer, log)
	h.server.playback = library.NewPlayback(h.store, finder, torrent.NewClient(fakeEngine(t).URL), nil, t.TempDir(), log)
	for episode, want := range map[int]any{5: true, 3: nil} {
		code, body := playOne(h, episode)
		if code != http.StatusBadGateway || body["notOut"] != want {
			t.Errorf("episode %d: %d %v, want notOut %v", episode, code, body, want)
		}
	}
}

func TestAnOldRawDoesNotOfferToWaitForSubtitles(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	airingShow(t, h, 6, time.Now().Add(6*24*time.Hour))
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	for age, want := range map[time.Duration]any{time.Hour: true, 90 * 24 * time.Hour: nil} {
		raw := indexer.Torrent{Title: "[Ohys-Raws] Show - 03 (NTV 1280x720 x264 AAC).mp4", InfoHash: strings.Repeat("a", 40),
			Seeders: 40, Size: 1 << 30, Category: "Anime - Raw", Published: time.Now().Add(-age)}
		finder := library.NewFinder(h.store, &stubIndexer{results: []indexer.Torrent{raw}}, log)
		h.server.playback = library.NewPlayback(h.store, finder, torrent.NewClient(fakeEngine(t).URL), nil, t.TempDir(), log)
		if _, body := playOne(h, 3); body["rawTitle"] != raw.Title || body["notOut"] != want {
			t.Errorf("a raw from %v ago: %v, want notOut %v", age, body, want)
		}
	}
}

func TestANetworkThatIsNotConnectedIsNamedWithoutEngineWords(t *testing.T) {
	inner := fmt.Errorf("%w: waiting for ProtonVPN to connect; torrents use only that network", torrent.ErrUnavailable)
	err := fmt.Errorf("list downloads: %w: engine /torrents: %w", torrent.ErrUnavailable, inner)
	if got := engineWords(err); got != "waiting for ProtonVPN to connect; torrents use only that network" {
		t.Errorf("got %q", got)
	}
	if got := engineWords(fmt.Errorf("no such file")); got != "no such file" {
		t.Errorf("another error became %q", got)
	}
}

func TestAnAiredEpisodeWithoutAReleaseSaysWhenItWasChecked(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	ctx := context.Background()
	airingShow(t, h, 6, time.Now().Add(6*24*time.Hour))
	if _, err := h.db.W.ExecContext(ctx, `INSERT INTO episode (anime_id, ep_key, number, title_en, air_date)
		VALUES (7,'4',4,'Four',?), (7,'5',5,'Five',?), (7,'6',6,'Six',?)`,
		time.Now().Add(-8*24*time.Hour).Unix(), time.Now().Add(-time.Hour).Unix(), time.Now().Add(6*24*time.Hour).Unix()); err != nil {
		t.Fatal(err)
	}
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	h.server.watcher = library.NewWatcher(h.store, library.NewFinder(h.store, h.indexer, log), log)
	rows := func() map[int]map[string]any {
		_, body := h.do(t, "GET", "/api/episodes?id=7")
		out := map[int]map[string]any{}
		for _, it := range body["items"].([]any) {
			row := it.(map[string]any)
			out[int(row["number"].(float64))] = row
		}
		return out
	}
	if got := rows(); got[5]["missing"] != true || got[5]["checkedAt"] != nil || got[4]["missing"] != nil || got[6]["missing"] != nil {
		t.Fatalf("before a check: %v", got)
	}
	if _, err := h.server.watcher.Poll(ctx); err != nil {
		t.Fatal(err)
	}
	if got := rows(); got[5]["missing"] != true || got[5]["checkedAt"] == nil {
		t.Errorf("after a check: %v", got[5])
	}
	if err := h.store.RecordFetched(ctx, strings.Repeat("a", 40), 7, 5); err != nil {
		t.Fatal(err)
	}
	if got := rows(); got[5]["missing"] != nil {
		t.Errorf("a release was found and the episode still reads as missing: %v", got[5])
	}
}
