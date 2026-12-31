package library

import (
	"context"
	"testing"
)

func TestMobileDataHoldsTheQueueWithoutPausingIt(t *testing.T) {
	d, st := pausableQueue(t)
	ctx := context.Background()
	stopped := 0
	d.track(&inFlight{animeID: 1, epKey: "3", stop: func() { stopped++ }})

	d.SetMetered(ctx, true)
	if stopped != 1 || !d.held() || !d.Stopped() || !d.Metered() {
		t.Fatalf("stopped %d, held %t: a download goes on over mobile data", stopped, d.held())
	}
	if saved, _ := st.Setting(ctx, pausedSetting); d.Paused() || saved == "true" {
		t.Error("mobile data was saved as the user's own pause")
	}
	d.SetMetered(ctx, false)
	if d.held() {
		t.Error("the queue still waits on Wi-Fi")
	}
	select {
	case <-d.wake:
	default:
		t.Error("Wi-Fi did not wake the queue")
	}
}

func TestMobileDataAndAPauseDoNotUndoEachOther(t *testing.T) {
	d, _ := pausableQueue(t)
	ctx := context.Background()
	if err := d.SetPaused(ctx, true); err != nil {
		t.Fatal(err)
	}
	d.SetMetered(ctx, true)
	d.SetMetered(ctx, false)
	if !d.Paused() || !d.held() {
		t.Error("Wi-Fi resumed a queue the user paused")
	}
	d.SetMetered(ctx, true)
	if err := d.SetPaused(ctx, false); err != nil {
		t.Fatal(err)
	}
	if !d.held() {
		t.Error("resuming by hand started downloads over mobile data")
	}
	select {
	case <-d.wake:
		t.Error("the queue woke while on mobile data")
	default:
	}
	d.SetMetered(ctx, false)
	if d.held() {
		t.Error("the queue still waits")
	}
}
