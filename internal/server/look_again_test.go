package server

import (
	"context"
	"net/http"
	"sync/atomic"
	"testing"
	"time"

	"yoru/internal/config"
	"yoru/internal/indexer"
	"yoru/internal/library"
	"yoru/internal/torrent"
)

type countingIndexer struct {
	stubIndexer
	asked atomic.Int32
}

func (c *countingIndexer) Search(ctx context.Context, q indexer.Query) ([]indexer.Torrent, error) {
	c.asked.Add(1)
	return c.stubIndexer.Search(ctx, q)
}

func TestLookingAgainFindsAnEpisodeWithoutStartingIt(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	site := &countingIndexer{}
	engine := torrent.NewClient(fakeEngine(t).URL)
	h.server.playback = library.NewPlayback(h.store, library.NewFinder(h.store, site, quiet), engine, nil, t.TempDir(), quiet)

	airingShow(t, h, 5, time.Now().Add(2*time.Hour))
	code, out := h.call(t, "GET", "/api/play/again?id=7&episode=5", "")
	if code != http.StatusOK || out["ready"] != nil || out["unaired"] != true || out["notOut"] != true || out["error"] == "" {
		t.Errorf("before it airs: %d %v", code, out)
	}
	if n := site.asked.Load(); n != 0 {
		t.Errorf("the release sites were asked %d times before it aired", n)
	}

	airingShow(t, h, 6, time.Now().Add(6*24*time.Hour))
	code, out = h.call(t, "GET", "/api/play/again?id=7&episode=5", "")
	if code != http.StatusOK || out["ready"] != nil || out["unaired"] != false || out["notOut"] != true || site.asked.Load() == 0 {
		t.Errorf("aired, no release yet: %d %v after %d searches", code, out, site.asked.Load())
	}

	site.results = []indexer.Torrent{{
		Title: "[SubsPlease] Show - 05 (1080p) [ABCD1234].mkv", InfoHash: "2222222222222222222222222222222222222222",
		Size: 1 << 30, Seeders: 50, SeedersKnown: true, Published: time.Now(),
	}}
	code, out = h.call(t, "GET", "/api/play/again?id=7&episode=5", "")
	if code != http.StatusOK || out["ready"] != true {
		t.Errorf("once it is out: %d %v", code, out)
	}
	if h.store.TorrentClaimed(t.Context(), "2222222222222222222222222222222222222222") {
		t.Error("looking again took the release")
	}

	if code, out := h.call(t, "GET", "/api/play/again", ""); code != http.StatusBadRequest {
		t.Errorf("without a show: %d %v", code, out)
	}
}
