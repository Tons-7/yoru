package library

import (
	"context"
	"errors"
	"net/http"
	"net/http/httptest"
	"slices"
	"strings"
	"testing"
	"testing/synctest"
	"time"

	"yoru/internal/indexer"
	"yoru/internal/score"
	"yoru/internal/store"
	"yoru/internal/torrent"
)

const fourthHash = "6666666666666666666666666666666666666666"

func inProcess(h http.Handler) http.RoundTripper {
	return roundTrip(func(r *http.Request) (*http.Response, error) {
		in := r.Clone(r.Context())
		if in.Body == nil {
			in.Body = http.NoBody
		}
		w := httptest.NewRecorder()
		h.ServeHTTP(w, in)
		if err := r.Context().Err(); err != nil {
			return nil, err
		}
		res := w.Result()
		res.Request = r
		return res, nil
	})
}

func (f *fakeEngine) finish(hash string) {
	f.mu.Lock()
	f.finished[hash] = true
	f.mu.Unlock()
}

func (f *fakeEngine) lists() (added, deleted []string) {
	f.mu.Lock()
	defer f.mu.Unlock()
	return slices.Clone(f.added), slices.Clone(f.deleted)
}

type slowLoop struct {
	*Prefetcher
	st      *store.Store
	engine  *fakeEngine
	reports int
}

func newSlowLoop(t *testing.T, releases ...indexer.Torrent) *slowLoop {
	t.Helper()
	st := prefetchStore(t)
	episodes := 12
	if _, err := st.ImportList(t.Context(),
		[]store.Anime{{ID: 1, Romaji: "Show", Synonyms: "[]", Genres: "[]", Episodes: &episodes}},
		nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	engine := newFakeEngine()
	tc := torrent.NewClient("http://engine.test").WithTransport(inProcess(engine.handler()))
	finder := NewFinder(st, fixedIndexer{results: releases}, discard())
	return &slowLoop{Prefetcher: NewPrefetcher(st, finder, tc, discard()), st: st, engine: engine}
}

func (l *slowLoop) onReport(t *testing.T, f func(n int)) {
	t.Helper()
	l.WhenSlow(func(animeID, episode int) {
		if animeID != 1 || episode != 2 {
			t.Errorf("show %d episode %d was reported slow, want show 1 episode 2", animeID, episode)
		}
		l.reports++
		f(l.reports)
	})
}

func (l *slowLoop) holdSlow(t *testing.T, manual bool) {
	t.Helper()
	if err := l.st.RecordTorrent(t.Context(), store.TorrentRecord{InfoHash: otherHash, EngineID: 50,
		Name: "[First] Show - 02 [1080p].mkv", AnimeID: 1, EpKey: "2", FilePath: "Show - 02.mkv",
		TotalSize: 1 << 30, Manual: manual}); err != nil {
		t.Fatal(err)
	}
	l.engine.ids[50] = otherHash
}

func (l *slowLoop) run(t *testing.T, pick string) (took time.Duration, err error) {
	t.Helper()
	ctx, cancel := context.WithTimeout(t.Context(), 3*time.Hour)
	defer cancel()
	start := time.Now()
	err = l.DownloadRelease(ctx, 1, 2, 1, score.DefaultPreferences(), queueStall, pick)
	return time.Since(start), err
}

func (l *slowLoop) source(t *testing.T) string {
	t.Helper()
	rec, _, err := l.st.TorrentForEpisode(t.Context(), 1, "2")
	if err != nil {
		t.Fatal(err)
	}
	return strings.ToLower(rec.InfoHash)
}

func fourReleases() []indexer.Torrent {
	return []indexer.Torrent{
		release(otherHash, "[First] Show - 02 [1080p].mkv", 500),
		release(thirdHash, "[Second] Show - 02 [1080p].mkv", 400),
		release(deadHash, "[Third] Show - 02 [1080p].mkv", 300),
		release(fourthHash, "[Fourth] Show - 02 [1080p].mkv", 200),
	}
}

func TestASlowQueuedReleaseIsSwitchedTwiceAndNoMore(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		l := newSlowLoop(t, fourReleases()...)
		l.onReport(t, func(n int) {
			if n == 2 {
				l.engine.finish(deadHash)
			}
		})

		took, err := l.run(t, "")
		if err != nil {
			t.Fatalf("after %s: %v", took, err)
		}
		added, deleted := l.engine.lists()
		if want := []string{otherHash, thirdHash, deadHash}; !slices.Equal(added, want) {
			t.Errorf("downloaded from %v, want %v", added, want)
		}
		if want := []string{otherHash, thirdHash}; !slices.Equal(deleted, want) {
			t.Errorf("deleted %v, want the two that were switched away from, %v", deleted, want)
		}
		if got := l.source(t); got != deadHash {
			t.Errorf("episode 2 is from %s, want the third release", got)
		}
		if l.reports != 2 {
			t.Errorf("reported slow %d times, want once per window after the last switch", l.reports)
		}
	})
}

func TestASlowReleaseWithEnoughPeersIsNotSwitched(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		l := newSlowLoop(t, fourReleases()...)
		l.engine.trickle[otherHash] = time.Second
		l.onReport(t, func(int) {})

		took, err := l.run(t, "")
		var stalled *torrent.StallError
		if !errors.As(err, &stalled) {
			t.Fatalf("after %s: %v, want it to wait out the stall", took, err)
		}
		if added, deleted := l.engine.lists(); l.reports != 0 || len(added) != 1 || len(deleted) != 0 {
			t.Errorf("reported %d, added %v, deleted %v; with %d peers the line is slow, not the release",
				l.reports, added, deleted, fewPeers)
		}
	})
}

func TestAReleasePickedByHandIsNeverSwitchedForBeingSlow(t *testing.T) {
	for _, tc := range []struct {
		name   string
		manual bool
		pick   string
	}{
		{"picked now", false, otherHash},
		{"picked before", true, ""},
	} {
		t.Run(tc.name, func(t *testing.T) {
			synctest.Test(t, func(t *testing.T) {
				l := newSlowLoop(t, fourReleases()...)
				l.holdSlow(t, tc.manual)
				l.onReport(t, func(n int) {
					if n == 2 {
						l.engine.finish(otherHash)
					}
				})

				if took, err := l.run(t, tc.pick); err != nil {
					t.Fatalf("after %s: %v", took, err)
				}
				if added, deleted := l.engine.lists(); len(added) != 0 || len(deleted) != 0 || l.source(t) != otherHash {
					t.Errorf("added %v, deleted %v, episode 2 is from %s; want the picked release left alone", added, deleted, l.source(t))
				}
				if l.reports != 2 {
					t.Errorf("reported slow %d times, want 2; the next download waits behind it otherwise", l.reports)
				}
			})
		})
	}
}

func TestASlowReleaseWithNoReplacementEndsWhenNothingArrives(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		l := newSlowLoop(t, fourReleases()[:1]...)
		l.holdSlow(t, false)
		l.onReport(t, func(int) {})

		took, err := l.run(t, "")
		var stalled *torrent.StallError
		if !errors.As(err, &stalled) {
			t.Fatalf("after %s: %v, want a stall", took, err)
		}
		if took < queueStall-time.Minute || took > queueStall+time.Minute {
			t.Errorf("gave up after %s, want about %s", took, queueStall)
		}
		if l.reports == 0 {
			t.Error("never reported slow")
		}
		if !l.engine.isPaused(50) || l.engine.wasDeleted(otherHash) {
			t.Error("a download that gave nothing should be paused and kept")
		}
	})
}

func TestASlowReleaseThatStillDeliversIsNotCutOff(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		l := newSlowLoop(t, fourReleases()[:1]...)
		l.holdSlow(t, false)
		arrive := func(n int64) {
			l.engine.mu.Lock()
			l.engine.progress = map[int][]int64{50: {n}}
			l.engine.mu.Unlock()
		}
		arrive(1)
		l.onReport(t, func(n int) {
			arrive(int64(n) + 1)
			if n == 6 {
				l.engine.finish(otherHash)
			}
		})

		took, err := l.run(t, "")
		if err != nil {
			t.Fatalf("after %s: %v, want it to go on while bytes arrive", took, err)
		}
		if took <= queueStall {
			t.Fatalf("took %s; the test must last longer than the stall of %s", took, queueStall)
		}
	})
}

func TestASlowDownloadStoodDownIsPaused(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		l := newSlowLoop(t, fourReleases()[:1]...)
		l.holdSlow(t, false)
		ctx, cancel := context.WithCancel(t.Context())
		defer cancel()
		l.onReport(t, func(int) { cancel() })

		err := l.Download(ctx, 1, 2, 1, score.DefaultPreferences(), queueStall)
		if !errors.Is(err, context.Canceled) {
			t.Fatalf("answered %v, want that it was stood down", err)
		}
		if !l.engine.isPaused(50) {
			t.Error("the download kept running after it was stood down")
		}
	})
}
