package server

import (
	"context"
	"fmt"
	"io"
	"log/slog"
	"strings"
	"testing"

	"yoru/internal/config"
	"yoru/internal/library"
	"yoru/internal/store"
	"yoru/internal/torrent"
)

func upNextKeys(t *testing.T, h *harness) string {
	t.Helper()
	code, body := h.call(t, "GET", "/api/upnext", "")
	if code != 200 {
		t.Fatalf("GET /api/upnext: HTTP %d", code)
	}
	var keys []string
	for _, raw := range body["items"].([]any) {
		it := raw.(map[string]any)
		keys = append(keys, fmt.Sprintf("%v:%v", it["animeId"], it["episode"]))
	}
	return strings.Join(keys, " ")
}

func TestUpNextRoutes(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	ctx := context.Background()
	current, twelve := "CURRENT", 12
	if _, err := h.store.ImportList(ctx, []store.Anime{
		{ID: 1, Romaji: "One", Episodes: &twelve, Synonyms: "[]", Genres: "[]"},
		{ID: 2, Romaji: "Two", Episodes: &twelve, Synonyms: "[]", Genres: "[]"},
	}, []store.Entry{{ID: 10, AnimeID: 2, Status: &current, Progress: 3, UpdatedAt: 1}}, store.ImportMerge); err != nil {
		t.Fatal(err)
	}

	for _, body := range []string{`{"animeId":1,"episode":5}`, `{"animeId":1,"episode":6}`} {
		if code, out := h.call(t, "POST", "/api/upnext", body); code != 200 || out["added"] != true {
			t.Fatalf("add %s: HTTP %d %v", body, code, out)
		}
	}
	if code, _ := h.call(t, "POST", "/api/upnext", `{"animeId":1}`); code != 400 {
		t.Errorf("an add without an episode: HTTP %d", code)
	}
	if code, out := h.call(t, "POST", "/api/upnext/fill", ""); code != 200 || out["added"] != float64(1) {
		t.Fatalf("fill: HTTP %d %v", code, out)
	}
	if got := upNextKeys(t, h); got != "1:5 1:6 2:4" {
		t.Fatalf("after fill: %q", got)
	}
	if code, _ := h.call(t, "POST", "/api/upnext/move", `{"animeId":2,"to":0}`); code != 200 {
		t.Fatalf("move: HTTP %d", code)
	}
	if got := upNextKeys(t, h); got != "2:4 1:5 1:6" {
		t.Fatalf("after move: %q", got)
	}

	_, after := h.call(t, "GET", "/api/upnext/after?id=2&episode=4", "")
	next, _ := after["next"].(map[string]any)
	then, _ := after["then"].(map[string]any)
	if after["fromList"] != true || next["animeId"] != float64(1) || next["episode"] != float64(5) ||
		then["episode"] != float64(6) || next["title"] != "One" {
		t.Errorf("after 2:4: %v", after)
	}

	follows := func() any {
		_, after := h.call(t, "GET", "/api/upnext/after?id=2&episode=4", "")
		next, _ := after["next"].(map[string]any)
		return next["episode"]
	}
	h.call(t, "POST", "/api/progress", `{"animeId":1,"episode":5,"position":60,"duration":1400}`)
	if got := follows(); got != float64(6) {
		t.Errorf("someone is watching 1:5, yet %v follows 2:4", got)
	}
	h.call(t, "POST", "/api/progress", `{"animeId":1,"episode":5,"position":70,"duration":1400,"final":true}`)
	if got := follows(); got != float64(5) {
		t.Errorf("nobody watches 1:5 now, yet %v follows 2:4", got)
	}

	h.call(t, "DELETE", "/api/upnext/1?episode=5", "")
	if got := upNextKeys(t, h); got != "2:4 1:6" {
		t.Fatalf("after removing 1:5: %q", got)
	}
	h.call(t, "DELETE", "/api/upnext/2", "")
	if got := upNextKeys(t, h); got != "1:6" {
		t.Fatalf("after removing show 2: %q", got)
	}
	if _, after := h.call(t, "GET", "/api/upnext/after?id=1&episode=6", ""); after["fromList"] != false {
		t.Errorf("only the playing episode left, yet the list leads: %v", after)
	}
	if code, out := h.call(t, "POST", "/api/upnext", `{"animeId":1,"episodes":[8,6,0,7]}`); code != 200 || out["added"] != float64(2) {
		t.Errorf("add three, one of them listed already: HTTP %d %v", code, out)
	}
	if got := upNextKeys(t, h); got != "1:6 1:7 1:8" {
		t.Errorf("after adding several: %q", got)
	}
	h.call(t, "DELETE", "/api/upnext", "")
	if got := upNextKeys(t, h); got != "" {
		t.Fatalf("after clearing: %q", got)
	}
}

func TestTheEpisodeAfterThisOneSaysWhenItHasNoRelease(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	twelve := 12
	if _, err := h.store.ImportList(t.Context(), []store.Anime{{ID: 1, Romaji: "One Show", Episodes: &twelve, Synonyms: "[]", Genres: "[]"}},
		nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	finder := library.NewFinder(h.store, h.indexer, log)
	h.server.playback = library.NewPlayback(h.store, finder, torrent.NewClient(fakeEngine(t).URL), nil, t.TempDir(), log)
	if _, after := h.call(t, "GET", "/api/upnext/after?id=1&episode=4", ""); after["noRelease"] != nil {
		t.Errorf("nobody looked yet: %v", after)
	}
	if _, err := finder.Find(t.Context(), library.Request{AnimeID: 1, Episode: 5}); err != nil {
		t.Fatal(err)
	}
	_, after := h.call(t, "GET", "/api/upnext/after?id=1&episode=4", "")
	if none, _ := after["noRelease"].(map[string]any); none["animeId"] != float64(1) || none["episode"] != float64(5) {
		t.Errorf("after a search that found nothing: %v", after)
	}
}
