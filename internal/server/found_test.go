package server

import (
	"context"
	"net/http"
	"testing"

	"yoru/internal/anilist"
	"yoru/internal/config"
)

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
