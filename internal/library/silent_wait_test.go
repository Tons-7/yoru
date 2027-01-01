package library

import (
	"context"
	"errors"
	"testing"
	"testing/synctest"
	"time"

	"yoru/internal/score"
	"yoru/internal/torrent"
)

func (l *slowLoop) runFor(t *testing.T, d time.Duration) error {
	t.Helper()
	ctx, cancel := context.WithTimeout(t.Context(), d)
	defer cancel()
	err := l.DownloadRelease(ctx, 1, 2, 1, score.DefaultPreferences(), queueStall, "")
	time.Sleep(time.Second)
	return err
}

func TestASilentReleaseGivesWayAfterTwoMinutes(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		l := newSlowLoop(t, release(otherHash, "[First] Show - 02 [1080p].mkv", 7), release(thirdHash, "[Second] Show - 02 [1080p].mkv", 11))
		l.holdSlow(t, false)
		l.engine.progress = map[int][]int64{50: {1 << 20}}
		l.engine.finish(thirdHash)
		took, err := l.run(t, "")
		if err != nil || l.source(t) != thirdHash {
			t.Fatalf("after %s: %v, episode 2 is from %s; want the better shared release", took, err, l.source(t))
		}
		if took > silentAfter+30*time.Second {
			t.Errorf("took %s, want about %s", took, silentAfter)
		}
	})
}

func TestASilentReleaseStaysWhenTheOthersAreShorterOnPeopleOrQuality(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		l := newSlowLoop(t, release(otherHash, "[First] Show - 02 [1080p].mkv", 7),
			release(thirdHash, "[Second] Show - 02 [1080p].mkv", 6), release(deadHash, "[Third] Show - 02 [480p].mkv", 90))
		l.holdSlow(t, false)
		l.engine.progress = map[int][]int64{50: {1 << 20}}
		l.onReport(t, func(int) {})
		took, err := l.run(t, "")
		var stalled *torrent.StallError
		if !errors.As(err, &stalled) || l.source(t) != otherHash {
			t.Fatalf("after %s: %v from %s, want it to keep its release", took, err, l.source(t))
		}
	})
}

func TestStandingDownDoesNotStartTheWaitAgain(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		l := newSlowLoop(t, release(otherHash, "[First] Show - 02 [1080p].mkv", 7), release(thirdHash, "[Second] Show - 02 [1080p].mkv", 11))
		l.holdSlow(t, false)
		l.engine.progress = map[int][]int64{50: {1 << 20}}
		l.engine.finish(thirdHash)
		for n := range 2 {
			if err := l.runFor(t, 50*time.Second); !errors.Is(err, context.DeadlineExceeded) {
				t.Fatalf("turn %d: %v, want it stood down", n, err)
			}
			time.Sleep(25 * time.Minute)
		}
		if err := l.runFor(t, 20*time.Second); !errors.Is(err, context.DeadlineExceeded) || l.source(t) != otherHash {
			t.Fatalf("%v from %s; a release needs a moment to connect after a break", err, l.source(t))
		}
		if err := l.runFor(t, time.Minute); err != nil || l.source(t) != thirdHash {
			t.Fatalf("%v from %s; the waits before each break must add up", err, l.source(t))
		}
	})
}

func TestTheLongWaitAddsUpOverBreaks(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		l := newSlowLoop(t, fourReleases()[:1]...)
		l.holdSlow(t, false)
		l.onReport(t, func(int) {})
		var waited time.Duration
		for range 20 {
			err := l.runFor(t, time.Minute)
			var stalled *torrent.StallError
			if errors.As(err, &stalled) {
				break
			}
			waited += time.Minute
			time.Sleep(20 * time.Minute)
		}
		if waited < queueStall-2*time.Minute || waited > queueStall+2*time.Minute {
			t.Fatalf("gave up after %s of waiting, want about %s", waited, queueStall)
		}
	})
}

func TestAnythingArrivingStartsTheWaitAgain(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		l := newSlowLoop(t, fourReleases()[:1]...)
		l.holdSlow(t, false)
		l.onReport(t, func(int) {})
		for n := range 15 {
			l.engine.mu.Lock()
			l.engine.progress = map[int][]int64{50: {int64(n + 1)}}
			l.engine.mu.Unlock()
			if err := l.runFor(t, time.Minute); !errors.Is(err, context.DeadlineExceeded) {
				t.Fatalf("turn %d: %v; it got something every time", n, err)
			}
		}
	})
}
