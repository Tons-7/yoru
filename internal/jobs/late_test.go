package jobs

import (
	"context"
	"errors"
	"testing"
	"testing/synctest"
	"time"
)

func TestAWaitEndsWhenTheClockSaysTheTimeIsPast(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		s := newScheduler()
		e := &entry{job: Job{Name: "release-watch", Every: 30 * time.Minute}, retime: make(chan struct{}, 1)}
		e.nextRun = time.Now().Round(0).Add(-8 * time.Hour)
		started := time.Now()
		if !s.sleep(t.Context(), e, 30*time.Minute, false) {
			t.Fatal("the wait was given up")
		}
		if took := time.Since(started); took > 2*time.Minute {
			t.Errorf("waited %s more after waking up", took)
		}

		e.nextRun = time.Now().Add(30 * time.Minute)
		started = time.Now()
		s.sleep(t.Context(), e, 30*time.Minute, false)
		if took := time.Since(started); took != 30*time.Minute {
			t.Errorf("a normal wait took %s", took)
		}
	})
}

func TestARunByHandThatWorksEndsTheLongWait(t *testing.T) {
	for _, every := range []time.Duration{time.Hour, 24 * time.Hour} {
		synctest.Test(t, func(t *testing.T) {
			ctx, cancel := context.WithCancel(t.Context())
			s := newScheduler()
			var runs []time.Time
			online := false
			s.Add(Job{Name: "watch", Every: every, OnStart: true, Run: func(context.Context) error {
				runs = append(runs, time.Now())
				if !online {
					return errors.New("no internet")
				}
				return nil
			}})
			s.Start(ctx)
			time.Sleep(2 * every)
			synctest.Wait()
			online = true
			time.Sleep(time.Minute)
			tried := len(runs)
			if err := s.Trigger("watch"); err != nil {
				t.Fatal(err)
			}
			synctest.Wait()
			if len(runs) != tried+1 {
				t.Fatalf("%d runs after one by hand, want %d", len(runs), tried+1)
			}
			byHand := runs[tried]
			if next := s.Status()[0].NextRun; !next.Equal(byHand.Add(every)) {
				t.Errorf("every %s: the next run is shown %s after the one by hand", every, next.Sub(byHand))
			}
			time.Sleep(every + time.Second)
			synctest.Wait()
			if len(runs) != tried+2 || runs[tried+1].Sub(byHand) != every {
				t.Errorf("every %s: ran %s after the one by hand", every, runs[len(runs)-1].Sub(byHand))
			}
			cancel()
			synctest.Wait()
		})
	}
}

func TestADailyJobThatFailsOnceIsTriedAgainTheSameDay(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		ctx, cancel := context.WithCancel(t.Context())
		s := newScheduler()
		var daily, hourly []time.Time
		s.Add(Job{Name: "seadex", Every: 24 * time.Hour, OnStart: true, Run: func(context.Context) error {
			daily = append(daily, time.Now())
			if len(daily) == 2 {
				return errors.New("no internet")
			}
			return nil
		}})
		s.Add(Job{Name: "hourly", Every: time.Hour, OnStart: true, Run: func(context.Context) error {
			hourly = append(hourly, time.Now())
			if len(hourly) == 2 {
				return errors.New("no internet")
			}
			return nil
		}})
		s.Start(ctx)
		time.Sleep(25 * time.Hour)
		if len(daily) != 3 {
			t.Fatalf("the daily job ran %d times, want one more try after it failed", len(daily))
		}
		if gap := daily[2].Sub(daily[1]); gap != startRetryAfter {
			t.Errorf("tried again after %s", gap)
		}
		if gap := hourly[2].Sub(hourly[1]); gap != 2*time.Hour {
			t.Errorf("the hourly job was tried again after %s, as before it should be 2h", gap)
		}
		cancel()
		synctest.Wait()
	})
}
