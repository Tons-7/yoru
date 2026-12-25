package library

import (
	"context"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"yoru/internal/indexer"
	"yoru/internal/score"
	"yoru/internal/torrent"
)

func TestAReleaseCutOffWhileItWasAddedIsRemoved(t *testing.T) {
	stagger, patience := raceStagger, racePatience
	raceStagger, racePatience = 20*time.Millisecond, 100*time.Millisecond
	t.Cleanup(func() { raceStagger, racePatience = stagger, patience })
	engine := newFakeEngine()
	engine.onAdd = func(hash string) {
		if hash == deadHash {
			time.Sleep(time.Second)
		}
	}
	p := newPlayback(t, engine, []indexer.Torrent{
		release(deadHash, "[Late] Sousou no Frieren - 01 [1080p].mkv", 900),
		release(goodHash, "[Live] Sousou no Frieren - 01 [1080p].mkv", 50),
	})
	rel, _, _, _, _, err := p.attach(t.Context(), PlayRequest{AnimeID: 1, Episode: 1, Season: 1, Prefs: score.DefaultPreferences()})
	if err != nil {
		t.Fatal(err)
	}
	if rel.Torrent.InfoHash != goodHash {
		t.Fatalf("played %s, want the one that was ready", rel.Torrent.InfoHash)
	}
	for end := time.Now().Add(5 * time.Second); !engine.wasDeleted(deadHash); time.Sleep(20 * time.Millisecond) {
		if time.Now().After(end) {
			t.Fatal("a release cut off while it was added keeps downloading")
		}
	}
	if engine.wasDeleted(goodHash) {
		t.Error("the release that plays was removed")
	}
}

func TestRetryAsksReleasesThatAllFailedAgain(t *testing.T) {
	engine := newFakeEngine()
	p := newPlayback(t, engine, []indexer.Torrent{release(goodHash, "[Live] Sousou no Frieren - 01 [1080p].mkv", 50)})
	var quiet atomic.Bool
	quiet.Store(true)
	real := engine.handler()
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if quiet.Load() && r.Method == http.MethodPost && r.URL.Path == "/torrents" {
			http.Error(w, "nobody answered", http.StatusInternalServerError)
			return
		}
		real.ServeHTTP(w, r)
	}))
	t.Cleanup(srv.Close)
	p.torrent = torrent.NewClient(srv.URL)
	req := PlayRequest{AnimeID: 1, Episode: 1, Season: 1, Prefs: score.DefaultPreferences()}
	if _, _, _, _, _, err := p.attach(context.Background(), req); err == nil || strings.Contains(err.Error(), "asking again") {
		t.Fatalf("with nobody answering: %v", err)
	}
	quiet.Store(false)
	if _, _, _, _, _, err := p.attach(context.Background(), req); err != nil {
		t.Fatalf("Retry failed from memory: %v", err)
	}
}
