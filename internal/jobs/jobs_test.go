package jobs

import (
	"context"
	"errors"
	"io"
	"log/slog"
	"sync/atomic"
	"testing"
	"testing/synctest"
	"time"
)

func newScheduler() *Scheduler {
	return New(slog.New(slog.NewTextHandler(io.Discard, nil)))
}

func TestRunsOnStartAndRecordsSuccess(t *testing.T) {
	s := newScheduler()
	var runs atomic.Int32

	s.Add(Job{
		Name: "seed", Every: time.Hour, OnStart: true,
		Run: func(context.Context) error { runs.Add(1); return nil },
	})

	ctx := t.Context()
	s.Start(ctx)

	waitFor(t, func() bool { return runs.Load() == 1 && s.Status()[0].Runs == 1 })

	st := s.Status()[0]
	if st.Runs != 1 || st.Failures != 0 || st.LastErr != "" {
		t.Fatalf("status = %+v", st)
	}
	if st.LastOK.IsZero() {
		t.Error("successful run not recorded")
	}
}

func TestFailureIsRecordedNotFatal(t *testing.T) {
	s := newScheduler()
	s.Add(Job{
		Name: "broken", Every: time.Hour, OnStart: true,
		Run: func(context.Context) error { return errors.New("upstream down") },
	})

	ctx := t.Context()
	s.Start(ctx)

	waitFor(t, func() bool { return s.Status()[0].Failures == 1 })

	st := s.Status()[0]
	if st.LastErr != "upstream down" {
		t.Errorf("lastError = %q", st.LastErr)
	}
	if !st.LastOK.IsZero() {
		t.Error("a failure must not count as a success")
	}
}

func TestPanicIsContained(t *testing.T) {
	s := newScheduler()
	s.Add(Job{
		Name: "panics", Every: time.Hour, OnStart: true,
		Run: func(context.Context) error { panic("boom") },
	})

	ctx := t.Context()
	s.Start(ctx)

	waitFor(t, func() bool { return s.Status()[0].Failures == 1 })
	if got := s.Status()[0].LastErr; got != "panic: boom" {
		t.Fatalf("lastError = %q", got)
	}
}

func TestNoOverlappingRuns(t *testing.T) {
	s := newScheduler()
	var concurrent, peak atomic.Int32

	release := make(chan struct{})
	s.Add(Job{
		Name: "slow", Every: time.Millisecond, OnStart: true,
		Run: func(context.Context) error {
			n := concurrent.Add(1)
			if n > peak.Load() {
				peak.Store(n)
			}
			<-release
			concurrent.Add(-1)
			return nil
		},
	})

	ctx := t.Context()
	s.Start(ctx)

	waitFor(t, func() bool { return s.Status()[0].Running })
	for range 5 {
		if err := s.Trigger("slow"); !errors.Is(err, ErrRunning) {
			t.Fatalf("a run by hand during a scheduled one = %v, want ErrRunning", err)
		}
		if err := s.RunAs("slow", func(context.Context) error { t.Error("another job's work ran over it"); return nil }); !errors.Is(err, ErrRunning) {
			t.Fatalf("other work during a scheduled run = %v, want ErrRunning", err)
		}
		time.Sleep(10 * time.Millisecond)
	}
	close(release)
	waitFor(t, func() bool { return s.Status()[0].Runs > 3 })

	if peak.Load() > 1 {
		t.Fatalf("%d concurrent runs of the same job", peak.Load())
	}
}

func TestARunByHandLastsAsLongAsTheScheduler(t *testing.T) {
	s := newScheduler()
	ended := make(chan error, 1)
	s.Add(Job{Name: "slow", Every: time.Hour, Run: func(ctx context.Context) error {
		<-ctx.Done()
		ended <- ctx.Err()
		return ctx.Err()
	}})
	ctx, cancel := context.WithCancel(t.Context())
	s.Start(ctx)
	if err := s.Trigger("slow"); err != nil {
		t.Fatal(err)
	}
	select {
	case err := <-ended:
		t.Fatalf("the run ended by itself: %v", err)
	case <-time.After(50 * time.Millisecond):
	}
	cancel()
	select {
	case <-ended:
	case <-time.After(3 * time.Second):
		t.Fatal("the run outlived the scheduler")
	}
	if !s.Wait(3 * time.Second) {
		t.Fatal("the scheduler still counts it as running")
	}
	if err := s.Trigger("slow"); !errors.Is(err, context.Canceled) {
		t.Fatalf("a run after the end = %v, want refused", err)
	}
}

func TestAJobAddedLaterStillRuns(t *testing.T) {
	s := newScheduler()
	s.Start(t.Context())
	var runs atomic.Int32
	s.Add(Job{Name: "late", Every: 5 * time.Millisecond, OnStart: true, Run: func(context.Context) error { runs.Add(1); return nil }})
	waitFor(t, func() bool { return runs.Load() > 2 })
}

func TestJobsAtTheStartTakeTurns(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		s := newScheduler()
		var began [3]time.Time
		at := time.Now()
		for i := range began {
			s.Add(Job{Name: string(rune('a' + i)), Every: time.Hour, OnStart: true,
				Run: func(context.Context) error { began[i] = time.Now(); return nil }})
		}
		ctx, cancel := context.WithCancel(t.Context())
		s.Start(ctx)
		if !s.Busy("c") {
			t.Error("a job waiting for its turn does not count as busy")
		}
		time.Sleep(10 * time.Second)
		synctest.Wait()
		for i, b := range began {
			if got := b.Sub(at); got != time.Duration(i)*startStagger {
				t.Errorf("job %d began after %s", i, got)
			}
		}
		cancel()
		s.Wait(time.Minute)
	})
}

func TestTriggerRunsImmediately(t *testing.T) {
	s := newScheduler()
	var runs atomic.Int32

	s.Add(Job{
		Name: "manual", Every: time.Hour,
		Run: func(context.Context) error { runs.Add(1); return nil },
	})

	if err := s.Trigger("manual"); err != nil {
		t.Fatal(err)
	}
	deadline := time.Now().Add(5 * time.Second)
	for runs.Load() != 1 && time.Now().Before(deadline) {
		time.Sleep(5 * time.Millisecond)
	}
	if runs.Load() != 1 {
		t.Fatalf("runs = %d", runs.Load())
	}
	if err := s.Trigger("missing"); err == nil {
		t.Error("triggering an unknown job should error")
	}
}

func TestTriggerWhileRunningSaysSo(t *testing.T) {
	s := newScheduler()
	release := make(chan struct{})
	s.Add(Job{
		Name: "slow", Every: time.Hour,
		Run: func(ctx context.Context) error {
			select {
			case <-release:
				return nil
			case <-ctx.Done():
				return ctx.Err()
			}
		},
	})
	s.Start(t.Context())
	defer close(release)

	if err := s.Trigger("slow"); err != nil {
		t.Fatal(err)
	}
	if err := s.Trigger("slow"); !errors.Is(err, ErrRunning) {
		t.Fatalf("second trigger = %v, want ErrRunning", err)
	}
}

func TestAManualSuccessResetsBackoff(t *testing.T) {
	s := newScheduler()
	var fail atomic.Bool
	fail.Store(true)
	s.Add(Job{
		Name: "flaky", Every: time.Hour,
		Run: func(context.Context) error {
			if fail.Load() {
				return errors.New("down")
			}
			return nil
		},
	})
	e := s.entry("flaky")
	s.execute(context.Background(), e)
	if e.consecutive != 1 {
		t.Fatalf("consecutive = %d after a failure", e.consecutive)
	}
	fail.Store(false)
	if err := s.Trigger("flaky"); err != nil {
		t.Fatal(err)
	}
	deadline := time.Now().Add(5 * time.Second)
	for time.Now().Before(deadline) {
		e.mu.Lock()
		done := !e.running && e.runs == 2
		c := e.consecutive
		e.mu.Unlock()
		if done {
			if c != 0 {
				t.Fatalf("consecutive = %d after a manual success", c)
			}
			return
		}
		time.Sleep(5 * time.Millisecond)
	}
	t.Fatal("the manual run never finished")
}

func TestBackoffGrowsAndIsCapped(t *testing.T) {
	base := time.Minute

	if backoff(base, 1) <= base {
		t.Error("first failure should already back off")
	}
	if backoff(base, 3) <= backoff(base, 1) {
		t.Error("backoff should grow with consecutive failures")
	}
	if got := backoff(time.Hour, 99); got > 6*time.Hour {
		t.Errorf("backoff = %s, want it capped", got)
	}
}

func TestAddIgnoresInvalidJobs(t *testing.T) {
	s := newScheduler()
	s.Add(Job{Name: "", Run: func(context.Context) error { return nil }})
	s.Add(Job{Name: "nofunc"})
	s.Add(Job{Name: "dup", Every: time.Hour, Run: func(context.Context) error { return nil }})
	s.Add(Job{Name: "dup", Every: time.Hour, Run: func(context.Context) error { return nil }})

	if got := len(s.Status()); got != 1 {
		t.Fatalf("registered %d jobs, want 1", got)
	}
}

func waitFor(t *testing.T, cond func() bool) {
	t.Helper()
	deadline := time.Now().Add(3 * time.Second)
	for !cond() {
		if time.Now().After(deadline) {
			t.Fatal("condition not met in time")
		}
		time.Sleep(5 * time.Millisecond)
	}
}

func TestBackoffNeverGoesUnderTheInterval(t *testing.T) {
	if got := backoff(24*time.Hour, 1); got != 24*time.Hour {
		t.Fatalf("backoff = %s, want the job's own interval", got)
	}
	if got := backoff(time.Minute, 2); got != 4*time.Minute {
		t.Fatalf("backoff = %s, want 4m", got)
	}
	if got := backoff(15*time.Minute, 5); got != 30*time.Minute {
		t.Fatalf("a 15 minute job waits %s after a long outage, want 30m", got)
	}
}

func TestAJobLateFromSleepWaitsForTheNetwork(t *testing.T) {
	now := time.Now()
	e := &entry{nextRun: now.Add(-6 * time.Hour)}
	if !e.overslept(now) {
		t.Error("a run six hours late wasn't seen as waking up")
	}
	e.nextRun = now.Add(-time.Second)
	if e.overslept(now) {
		t.Error("a run on time was held back")
	}
}
