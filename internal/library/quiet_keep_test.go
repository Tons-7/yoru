package library

import (
	"context"
	"net/http/httptest"
	"testing"

	"yoru/internal/store"
	"yoru/internal/torrent"
)

func quietFixture(t *testing.T) (*store.Store, *fakeEngine, func() *Downloader) {
	t.Helper()
	engine := newFakeEngine()
	srv := httptest.NewServer(engine.handler())
	t.Cleanup(srv.Close)
	st := prefetchStore(t)
	return st, engine, func() *Downloader {
		return NewDownloader(st, NewPrefetcher(st, nil, torrent.NewClient(srv.URL), discard()), nil, discard())
	}
}

func TestWhichUnfinishedDownloadsGoOnAfterARestart(t *testing.T) {
	pin := func(t *testing.T, st *store.Store, hash string) {
		if err := st.PinCache(t.Context(), hash, 1, true); err != nil {
			t.Fatal(err)
		}
	}
	started := func(t *testing.T, st *store.Store) {
		if _, err := st.SavePlayback(t.Context(), store.PlaybackState{AnimeID: 7, EpKey: "1", Position: 30, Duration: 1400, Played: 30}); err != nil {
			t.Fatal(err)
		}
	}
	whole := func(t *testing.T, st *store.Store, wanted string) {
		if err := st.SetSetting(t.Context(), "cache.prefetch_full", wanted); err != nil {
			t.Fatal(err)
		}
	}
	resume := func(t *testing.T, d *Downloader, st *store.Store, hash string) {
		d.SetUserPaused(hash, false)
		if err := st.SetHandResumed(t.Context(), hash, true); err != nil {
			t.Fatal(err)
		}
	}
	const hash = goodHash
	for _, tc := range []struct {
		name   string
		before func(t *testing.T, d *Downloader, st *store.Store)
		after  func(d *Downloader)
		goesOn bool
	}{
		{"left alone", nil, nil, false},
		{"resumed by hand", func(t *testing.T, d *Downloader, st *store.Store) { resume(t, d, st, hash) }, nil, true},
		{"resumed by hand, then paused by hand", func(t *testing.T, d *Downloader, st *store.Store) {
			resume(t, d, st, hash)
			d.SetUserPaused(hash, true)
		}, nil, false},
		{"paused by hand, then resumed by hand", func(t *testing.T, d *Downloader, st *store.Store) {
			d.SetUserPaused(hash, true)
			resume(t, d, st, hash)
		}, nil, true},
		{"playing", func(t *testing.T, _ *Downloader, st *store.Store) { pin(t, st, hash) }, nil, true},
		{"playing, though paused by hand", func(t *testing.T, d *Downloader, st *store.Store) {
			d.SetUserPaused(hash, true)
			pin(t, st, hash)
		}, nil, true},
		{"watched in part, whole episodes not wanted", func(t *testing.T, _ *Downloader, st *store.Store) {
			whole(t, st, "false")
			started(t, st)
		}, nil, false},
		{"watched in part, whole episodes wanted", func(t *testing.T, _ *Downloader, st *store.Store) {
			whole(t, st, "true")
			started(t, st)
		}, nil, true},
		{"watched in part, whole episodes wanted, paused by hand", func(t *testing.T, d *Downloader, st *store.Store) {
			whole(t, st, "true")
			started(t, st)
			d.SetUserPaused(hash, true)
		}, nil, false},
		{"already asked for since the start", nil, func(d *Downloader) { d.prefetch.claimWhile(hash) }, true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			st, engine, launch := quietFixture(t)
			episode(t, st, hash, 1, 7, 1)
			engine.ids[1] = hash
			if tc.before != nil {
				tc.before(t, launch(), st)
			}

			d := launch()
			if tc.after != nil {
				tc.after(d)
			}
			d.Quiet(context.Background())

			if goesOn := !engine.isPaused(1); goesOn != tc.goesOn {
				t.Errorf("goes on after a restart: %v, want %v", goesOn, tc.goesOn)
			}
		})
	}
}

func TestADownloadInTheLineWaitsForItsTurnAfterARestart(t *testing.T) {
	st, engine, launch := quietFixture(t)
	episode(t, st, goodHash, 1, 7, 1)
	engine.ids[1] = goodHash
	engine.paused[1] = true
	if err := st.SetHandResumed(t.Context(), goodHash, true); err != nil {
		t.Fatal(err)
	}
	if _, err := st.Enqueue(t.Context(), 7, 1, []int{1}); err != nil {
		t.Fatal(err)
	}
	launch().startResumed(t.Context())
	if !engine.isPaused(1) {
		t.Error("the download started outside the line")
	}
}

func TestPausingByHandForgetsAnEarlierResume(t *testing.T) {
	st, _, launch := quietFixture(t)
	d := launch()
	for _, hash := range []string{goodHash, otherHash} {
		if err := st.SetHandResumed(t.Context(), hash, true); err != nil {
			t.Fatal(err)
		}
	}

	d.SetUserPaused(goodHash, true)

	if resumed := st.HandResumed(t.Context()); resumed[goodHash] || !resumed[otherHash] {
		t.Errorf("remembered as resumed: %v, want only the download that was not paused", resumed)
	}
}
