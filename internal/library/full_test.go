package library

import (
	"context"
	"fmt"
	"testing"
	"time"

	"yoru/internal/score"
	"yoru/internal/store"
)

func TestAFullStorageIsToldAndLoadsOnOnceThereIsRoom(t *testing.T) {
	engine := newFakeEngine()
	p, _, st := aheadPrefetcher(t, engine, release(goodHash, "[Best] Sousou no Frieren - 02 [1080p BluRay].mkv", 900))
	ctx := context.Background()
	st.SetSetting(ctx, "cache.budget_bytes", "1024")
	st.SetSetting(ctx, "cache.prefetch_next", "true")
	p.WithRoom(func(context.Context, int64, int) bool { return false })

	wait := func(what string, ok func() bool) {
		t.Helper()
		for end := time.Now().Add(10 * time.Second); time.Now().Before(end); time.Sleep(20 * time.Millisecond) {
			if ok() {
				return
			}
		}
		t.Fatal(what)
	}
	added := func() int {
		engine.mu.Lock()
		defer engine.mu.Unlock()
		return len(engine.added)
	}

	if p.NoRoomFor(ctx, 1) {
		t.Fatal("full before anything was tried")
	}
	p.Next(1, 1, 1, score.DefaultPreferences())
	wait("a refused episode was never told", func() bool { return p.NoRoomFor(ctx, 1) })
	if p.NoRoomFor(ctx, 2) {
		t.Error("told for a show that isn't playing")
	}
	if added() != 0 {
		t.Fatal("loaded although there was no room")
	}

	st.SetSetting(ctx, "cache.prefetch_next", "false")
	if p.NoRoomFor(ctx, 1) {
		t.Error("told although loading ahead is off")
	}
	st.SetSetting(ctx, "cache.prefetch_next", "true")

	st.SetSetting(ctx, "cache.budget_bytes", "10737418240")
	wait("the episode wasn't loaded once there was room", func() bool { return !p.NoRoomFor(ctx, 1) && added() == 1 })
}

func TestOneKeptEpisodeHoldsItsPackUntilTheWatchedOnesAreRemovedByHand(t *testing.T) {
	c, st := newCache(t)
	ctx := context.Background()
	if err := st.SetSetting(ctx, "cache.budget_bytes", fmt.Sprint(int64(1)<<30)); err != nil {
		t.Fatal(err)
	}
	var paths []string
	for ep := 1; ep <= 4; ep++ {
		paths = append(paths, packEpisode(t, c, st, ep-1, ep))
	}
	if _, err := st.MarkWatched(ctx, 7, 3); err != nil {
		t.Fatal(err)
	}
	if _, err := st.KeepFile(ctx, "pack", 1, true); err != nil {
		t.Fatal(err)
	}
	onDisk := func() string {
		out := ""
		for i, path := range paths {
			if fileExists(path) {
				out += fmt.Sprint(i + 1)
			}
		}
		return out
	}

	if _, err := c.Tidy(ctx); err != nil {
		t.Fatal(err)
	}
	if c.MakeRoom(ctx, 1<<30, 7) {
		t.Error("said there is room beside a pack over the limit")
	}
	if left := onDisk(); left != "1234" {
		t.Fatalf("episodes %s are left before anyone asked, want all four", left)
	}

	if going, err := c.WatchedOf(ctx, 7); err != nil || len(going) != 2 {
		t.Fatalf("offers %d (%v), want episodes 1 and 3", len(going), err)
	}
	if n, err := c.RemoveWatched(ctx, 7); err != nil || n != 2 {
		t.Fatalf("removed %d (%v), want 2", n, err)
	}
	if left := onDisk(); left != "24" {
		t.Errorf("episodes %s are left, want the kept 2 and the unseen 4", left)
	}
}

func TestRemoveWatchedTakesOnlyWhatWasWatchedAndNotKept(t *testing.T) {
	c, st := newCache(t)
	ctx := context.Background()
	for ep := 1; ep <= 4; ep++ {
		episode(t, st, "ep"+string(rune('0'+ep)), ep, 7, ep)
	}
	episode(t, st, "other", 1, 8, 1)
	if _, err := st.MarkWatched(ctx, 7, 3); err != nil {
		t.Fatal(err)
	}
	if _, err := st.MarkWatched(ctx, 8, 1); err != nil {
		t.Fatal(err)
	}
	if _, err := st.KeepFile(ctx, "ep2", 2, true); err != nil {
		t.Fatal(err)
	}

	going, err := c.WatchedOf(ctx, 7)
	if err != nil || len(going) != 2 {
		t.Fatalf("would remove %d (%v), want episodes 1 and 3", len(going), err)
	}
	if left := hashes(t, st); len(left) != 5 {
		t.Fatalf("asking removed something: %v", left)
	}
	c.HoldAutoDelete(7, time.Minute)
	if n, err := c.RemoveWatched(ctx, 7); err != nil || n != 2 {
		t.Fatalf("removed %d (%v), want 2", n, err)
	}
	left := hashes(t, st)
	if left["ep1"] || left["ep3"] || !left["ep2"] || !left["ep4"] || !left["other"] {
		t.Errorf("left = %v", left)
	}
	var none []store.CacheEntry
	if none, _ = c.WatchedOf(ctx, 7); len(none) != 0 {
		t.Errorf("still offers %d", len(none))
	}
}
