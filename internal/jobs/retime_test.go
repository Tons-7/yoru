package jobs

import (
	"context"
	"errors"
	"sync/atomic"
	"testing"
	"testing/synctest"
	"time"
)

func TestRetimeAppliesANewIntervalWithoutWaitingOutTheOld(t *testing.T) {
	s := newScheduler()
	var runs atomic.Int32
	var every atomic.Int64
	every.Store(int64(time.Hour))

	s.Add(Job{
		Name: "sync", Every: time.Hour, OnStart: true,
		Interval: func() time.Duration { return time.Duration(every.Load()) },
		Run:      func(context.Context) error { runs.Add(1); return nil },
	})
	s.Start(t.Context())
	waitFor(t, func() bool { return runs.Load() == 1 })

	s.Retime("sync")
	time.Sleep(100 * time.Millisecond)
	if runs.Load() != 1 {
		t.Fatal("a retime with the same hour-long interval ran the job early")
	}
	if next := s.Status()[0].NextRun; time.Until(next) < 59*time.Minute {
		t.Fatalf("next run moved to %v from now", time.Until(next))
	}

	every.Store(int64(50 * time.Millisecond))
	s.Retime("sync", "no such job")
	waitFor(t, func() bool { return runs.Load() >= 2 })
}

func TestBusyFromTheStartUntilTheFirstRunEnds(t *testing.T) {
	s := newScheduler()
	release := make(chan struct{})
	s.Add(Job{
		Name: "watch", Every: time.Hour, OnStart: true,
		Run: func(context.Context) error { <-release; return nil },
	})
	s.Add(Job{Name: "later", Every: time.Hour, Run: func(context.Context) error { return nil }})

	if !s.Busy("watch") || s.Busy("later") || s.Busy("no such job") {
		t.Fatal("before starting, only the job due at once is busy")
	}
	s.Start(t.Context())
	waitFor(t, func() bool { return s.Status()[0].Running })
	if !s.Busy("later", "watch") {
		t.Fatal("not busy while it runs")
	}
	close(release)
	waitFor(t, func() bool { return !s.Busy("watch", "later") })
}

func TestADailyJobThatFailsAtTheStartIsTriedAgainTheSameDay(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		s := newScheduler()
		var runs atomic.Int32
		var online atomic.Bool
		s.Add(Job{
			Name: "corpus", Every: 24 * time.Hour, OnStart: true,
			Run: func(context.Context) error {
				runs.Add(1)
				if !online.Load() {
					return errors.New("offline")
				}
				return nil
			},
		})
		s.Start(t.Context())
		time.Sleep(40 * time.Minute)
		synctest.Wait()
		if n := runs.Load(); n != 4 {
			t.Fatalf("%d runs in the first 40 minutes offline, want 4 (at 0, 5, 15 and 35)", n)
		}
		online.Store(true)
		time.Sleep(time.Hour)
		synctest.Wait()
		if n := runs.Load(); n != 5 {
			t.Fatalf("%d runs an hour after the internet came back, want 5", n)
		}
		time.Sleep(20 * time.Hour)
		synctest.Wait()
		if n := runs.Load(); n != 5 {
			t.Fatalf("%d runs, want the daily pace after a good run", n)
		}
	})
}

func TestRetimeKeepsTheShortRetryAfterAFailedStart(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		s := newScheduler()
		var runs atomic.Int32
		s.Add(Job{
			Name: "sync", Every: time.Hour, OnStart: true,
			Run: func(context.Context) error {
				if runs.Add(1) == 1 {
					return errors.New("offline")
				}
				return nil
			},
		})
		s.Start(t.Context())
		synctest.Wait()
		if n := runs.Load(); n != 1 {
			t.Fatalf("%d runs at the start, want 1", n)
		}
		s.Retime("sync")
		synctest.Wait()
		if n := runs.Load(); n != 1 {
			t.Fatalf("a retime ran the job early: %d runs", n)
		}
		time.Sleep(startRetryAfter)
		synctest.Wait()
		if n := runs.Load(); n != 2 {
			t.Fatalf("%d runs after the short retry, want 2", n)
		}
	})
}
