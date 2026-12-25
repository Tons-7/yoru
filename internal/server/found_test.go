package server

import (
	"context"
	"log/slog"
	"net/http"
	"testing"
	"time"

	"yoru/internal/anilist"
	"yoru/internal/config"
	"yoru/internal/indexer"
	"yoru/internal/library"
)

func TestAFinishedShowIsSearchedAgainWhileEpisodesAreMissing(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	ctx := context.Background()
	h.server.finder = library.NewFinder(h.store, h.indexer, slog.New(slog.DiscardHandler))
	status, title, count := "FINISHED", "Show", 3
	if _, err := h.server.importer.Save(ctx, []anilist.Media{{ID: 7, Status: &status, Title: anilist.Title{Romaji: &title}, Episodes: &count}}); err != nil {
		t.Fatal(err)
	}
	if _, err := h.store.SaveDerivedEpisodes(ctx, 7, []int{1}); err != nil {
		t.Fatal(err)
	}
	h.indexer.results = []indexer.Torrent{{Title: "[Group] Show - 02 [1080p].mkv", InfoHash: "2222222222222222222222222222222222222222", Seeders: 50, SeedersKnown: true, Size: 1 << 30}}

	if _, body := h.do(t, "GET", "/api/episodes?id=7"); body["derivePending"] != false {
		t.Error("searched again on the day of the last search")
	}
	if _, err := h.db.W.Exec(`UPDATE corpus_source SET refreshed_at = refreshed_at - 2*86400`); err != nil {
		t.Fatal(err)
	}
	h.do(t, "GET", "/api/episodes?id=7")
	for range 100 {
		var n int
		if err := h.db.R.QueryRow(`SELECT count(*) FROM episode WHERE anime_id = 7`).Scan(&n); err != nil {
			t.Fatal(err)
		}
		if n == 2 && !h.server.derivingNow(7) {
			return
		}
		time.Sleep(50 * time.Millisecond)
	}
	t.Error("the release found since was never added")
}

func TestAnEpisodeWithAReleaseIsFoundAndTheFeedSaysSo(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	ctx := context.Background()
	status, title, count := "FINISHED", "Show", 3
	if _, err := h.server.importer.Save(ctx, []anilist.Media{{ID: 7, Status: &status, Title: anilist.Title{Romaji: &title}, Episodes: &count}}); err != nil {
		t.Fatal(err)
	}

	_, feed := h.do(t, "GET", "/api/notifications")
	before, _ := feed["releases"].(string)
	if before == "" {
		t.Fatalf("the feed carries no release stamp: %v", feed)
	}
	if err := h.store.RecordFetched(ctx, "1111111111111111111111111111111111111111", 7, 2); err != nil {
		t.Fatal(err)
	}
	_, feed = h.do(t, "GET", "/api/notifications")
	if after, _ := feed["releases"].(string); after == before {
		t.Errorf("a release found by the watcher left the stamp at %q, so open lists would not refresh", after)
	}

	res, body := h.do(t, "GET", "/api/episodes?id=7")
	if res.StatusCode != http.StatusOK {
		t.Fatalf("episodes: %d %v", res.StatusCode, body)
	}
	items, _ := body["items"].([]any)
	if len(items) != 3 {
		t.Fatalf("want 3 planned episodes, got %v", items)
	}
	for i, it := range items {
		ep := it.(map[string]any)
		found := ep["found"] == true
		if ep["planned"] != true || found != (i == 1) {
			t.Errorf("episode %d: planned %v found %v; only episode 2 has a release", i+1, ep["planned"], ep["found"])
		}
	}
	if body["derivePending"] != false {
		t.Errorf("derivePending = %v with nothing deriving", body["derivePending"])
	}
}
