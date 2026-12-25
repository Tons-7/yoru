package library

import (
	"context"
	"errors"
	"net/http/httptest"
	"strings"
	"testing"
	"testing/synctest"
	"time"

	"yoru/internal/indexer"
	"yoru/internal/score"
	"yoru/internal/torrent"
)

type lateSite struct {
	name    string
	wait    time.Duration
	results []indexer.Torrent
	err     error
}

func (s lateSite) Name() string { return s.name }

func (s lateSite) Search(context.Context, indexer.Query) ([]indexer.Torrent, error) {
	time.Sleep(s.wait)
	return s.results, s.err
}

func TestPlayDoesNotWaitForASilentSite(t *testing.T) {
	st := monsterStore(t)
	good := []indexer.Torrent{release(goodHash, "[sam] Monster - 03 [1080p].mkv", 40)}
	ask := PlayRequest{AnimeID: 19, Episode: 3, Season: 1, Prefs: score.DefaultPreferences()}
	smaller := []indexer.Torrent{release(strings.Repeat("7", 40), "[sam] Monster - 03 [720p].mkv", 40)}
	hi10 := []indexer.Torrent{release(strings.Repeat("8", 40), "[sam] Monster - 03 [1080p][Hi10P].mkv", 40)}
	for name, c := range map[string]struct {
		fast []indexer.Torrent
		slow lateSite
		want time.Duration
	}{
		"the fast site has it":             {good, lateSite{name: "slow", wait: 30 * time.Second, err: errors.New("down")}, 4 * time.Second},
		"only the slow one":                {nil, lateSite{name: "slow", wait: 20 * time.Second, results: good}, 20 * time.Second},
		"the fast one has a smaller one":   {smaller, lateSite{name: "slow", wait: 20 * time.Second, results: good}, 20 * time.Second},
		"the fast one has only a fallback": {hi10, lateSite{name: "slow", wait: 20 * time.Second, results: good}, 20 * time.Second},
	} {
		t.Run(name, func(t *testing.T) {
			synctest.Test(t, func(t *testing.T) {
				sites := indexer.Multi{Sources: []indexer.Source{
					indexer.NewCached(lateSite{name: "fast", wait: time.Second, results: c.fast}),
					indexer.NewCached(c.slow),
				}}
				p := NewPlayback(st, NewFinder(st, sites, discard()), nil, nil, t.TempDir(), discard())
				began := time.Now()
				got, _, err := p.candidates(t.Context(), ask)
				if err != nil || len(got) == 0 || got[0].Torrent.InfoHash != goodHash {
					t.Fatalf("%d releases, not the good one first, err %v", len(got), err)
				}
				if took := time.Since(began); took < c.want || took > c.want+2*time.Second {
					t.Errorf("took %s, want about %s", took, c.want)
				}
				time.Sleep(time.Minute)
			})
		})
	}
}

func TestAFailedStartAsksTheSiteItDidNotWaitFor(t *testing.T) {
	quickRace(t)
	st := monsterStore(t)
	dead := []indexer.Torrent{release(deadHash, "[sam] Monster - 03 [1080p].mkv", 40)}
	good := []indexer.Torrent{release(goodHash, "[sam] Monster - 03 [1080p].mkv", 30)}
	sites := indexer.Multi{Sources: []indexer.Source{
		indexer.NewCached(lateSite{name: "fast", results: dead}),
		indexer.NewCached(lateSite{name: "slow", wait: 4 * time.Second, results: good}),
	}}
	engine := newFakeEngine(deadHash)
	srv := httptest.NewServer(engine.handler())
	t.Cleanup(srv.Close)
	p := NewPlayback(st, NewFinder(st, sites, discard()), torrent.NewClient(srv.URL), nil, t.TempDir(), discard())
	got, _, _, _, _, err := p.attach(t.Context(), PlayRequest{AnimeID: 19, Episode: 3, Season: 1, Prefs: score.DefaultPreferences()})
	if err != nil || got.Torrent.InfoHash != goodHash {
		t.Fatalf("attach = %s, %v; want the release of the site that answered late", got.Torrent.InfoHash, err)
	}
}
