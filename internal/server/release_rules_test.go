package server

import (
	"context"
	"net/http"
	"testing"
	"time"

	"yoru/internal/config"
	"yoru/internal/indexer"
	"yoru/internal/jobs"
	"yoru/internal/library"
)

func TestTurningAutoDownloadOffEndsTheShowsWaits(t *testing.T) {
	h, _ := downloadsHarness(t)
	ctx := t.Context()
	h.server.watcher = library.NewWatcher(h.store, library.NewFinder(h.store, h.indexer, quiet), quiet)
	pref := func(value string) {
		if code, out := h.call(t, "POST", "/api/prefs", `{"animeId":1,"key":"autodownload.enabled","value":"`+value+`"}`); code != http.StatusOK {
			t.Fatalf("answered %d %v", code, out)
		}
	}
	pref("true")
	if _, err := h.store.WaitSince(ctx, 1, 9); err != nil {
		t.Fatal(err)
	}
	pref("false")
	if waits, err := h.store.Waits(ctx, 0); err != nil || len(waits) != 0 {
		t.Fatalf("waits %+v, %v; want none with auto-download off", waits, err)
	}
}

func TestSavingReleaseSitesLooksForReleasesAtOnce(t *testing.T) {
	h := newHarness(t, config.Config{}, nil, func(d *Deps) { d.Sites = indexer.NewSites() })
	looked := make(chan struct{}, 1)
	s := jobs.New(quiet)
	s.Add(jobs.Job{Name: "release-watch", Every: time.Hour, Run: func(context.Context) error {
		looked <- struct{}{}
		return nil
	}})
	h.server.jobs = s
	res, body := sendJSON(t, h, "PUT", "/api/sites", map[string]any{"sites": []indexer.Site{{Type: "nyaa", URL: "https://nyaa.example"}}})
	if res.StatusCode != http.StatusOK {
		t.Fatalf("save: HTTP %d %v", res.StatusCode, body)
	}
	select {
	case <-looked:
	case <-time.After(5 * time.Second):
		t.Fatal("a new site is not searched until the next timed check")
	}
}
