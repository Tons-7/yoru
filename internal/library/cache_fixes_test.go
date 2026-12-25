package library

import (
	"context"
	"os"
	"path/filepath"
	"testing"
	"time"

	"yoru/internal/store"
)

func TestAutoDeleteSparesARewatchOfACompletedShow(t *testing.T) {
	c, st := newCache(t)
	ctx := context.Background()
	if err := st.SetSetting(ctx, "cache.autodelete", "now"); err != nil {
		t.Fatal(err)
	}
	if _, err := st.MarkWatched(ctx, 7, 12); err != nil {
		t.Fatal(err)
	}
	if err := st.SetListStatus(ctx, 7, "COMPLETED", -1); err != nil {
		t.Fatal(err)
	}
	for ep := 1; ep <= 3; ep++ {
		episode(t, st, "ep"+string(rune('0'+ep)), ep, 7, ep)
	}
	for range 7 {
		if _, err := st.SavePlayback(ctx, store.PlaybackState{AnimeID: 7, EpKey: "1", Position: 1390, Duration: 1400, Played: 120}); err != nil {
			t.Fatal(err)
		}
	}
	watched, _ := st.WatchedEpisodes(ctx, 7)
	if !watched[1] || watched[2] || watched[3] {
		t.Fatalf("watched = %v, want only the episode finished here", watched)
	}

	if n, _ := c.AutoDelete(ctx, 7); n != 1 {
		t.Fatalf("removed %d, want only episode 1", n)
	}
	left := hashes(t, st)
	if left["ep1"] || !left["ep2"] || !left["ep3"] {
		t.Fatalf("left = %v", left)
	}
}

func TestAutoDeleteSparesAReplay(t *testing.T) {
	c, st := newCache(t)
	ctx := context.Background()
	st.SetSetting(ctx, "cache.autodelete", "now")
	play := func(ep string, position, played float64, at time.Time) {
		t.Helper()
		if _, err := st.SavePlayback(ctx, store.PlaybackState{AnimeID: 7, EpKey: ep, Position: position, Duration: 100, Played: played, At: at}); err != nil {
			t.Fatal(err)
		}
	}
	finish := func(ep string, at time.Time) {
		t.Helper()
		play(ep, 40, 60, at)
		play(ep, 98, 60, at)
	}
	month := time.Now().Add(-30 * 24 * time.Hour)
	for _, ep := range []string{"1", "2", "3"} {
		finish(ep, month)
	}
	for ep := 1; ep <= 3; ep++ {
		episode(t, st, "ep"+string(rune('0'+ep)), ep, 7, ep)
	}
	if n, _ := c.AutoDelete(ctx, 7); n != 0 {
		t.Fatalf("removed %d episodes fetched again after they were watched", n)
	}

	finish("1", time.Time{})
	play("2", 50, 30, time.Time{})
	if animeID, ep, ok := st.LastPlayed(ctx); !ok || animeID != 7 || ep != "2" {
		t.Errorf("last played = %d %q %v, want the replay left halfway", animeID, ep, ok)
	}
	if n, _ := c.AutoDelete(ctx, 7); n != 1 {
		t.Errorf("removed %d, want only the episode finished again", n)
	}
	if left := hashes(t, st); left["ep1"] || !left["ep2"] || !left["ep3"] {
		t.Fatalf("left = %v", left)
	}

	time.Sleep(1100 * time.Millisecond)
	st.MarkWatched(ctx, 7, 2)
	if c.AutoDelete(ctx, 7); hashes(t, st)["ep2"] {
		t.Error("an episode ticked by hand halfway through stays")
	}
}

func TestEvictionOrderAgesAPackByItsNewestFile(t *testing.T) {
	old := entry("pack", 4<<30, 10, false, false)
	fresh := entry("pack", 4<<30, 100, false, false)
	single := entry("single", 2<<30, 50, false, false)
	got := evictionOrder([]store.CacheEntry{old, single, fresh}, nil, episodeRef{})
	if len(got) != 3 || got[0].InfoHash != "single" {
		t.Fatalf("order = %+v, want the single file first", got)
	}
}

func TestClearReportsEveryFileOfAPack(t *testing.T) {
	c, st := newCache(t)
	cache(t, st, "batch", 1, 3<<30, false)
	cache(t, st, "batch", 2, 3<<30, false)
	removed, freed, _, err := c.Clear(context.Background(), false)
	if err != nil || removed != 1 || freed != 6<<30 {
		t.Fatalf("removed %d freed %d err %v", removed, freed, err)
	}
}

func TestPausedDownloadNeverCountsAsStalled(t *testing.T) {
	c, st, engine := restartFixture(t, 0)
	ctx := context.Background()
	old := stalledAfter
	stalledAfter = 50 * time.Millisecond
	t.Cleanup(func() { stalledAfter = old })

	engine.ids[1] = "abc"
	engine.paused[1] = true
	record(t, st, "abc", "Frieren - 05", 0)
	for range 3 {
		if err := c.refresh(ctx); err != nil {
			t.Fatal(err)
		}
		time.Sleep(30 * time.Millisecond)
	}
	if c.stalled()["abc"] {
		t.Fatal("a paused download was read as stalled")
	}

	engine.paused[1] = false
	for range 3 {
		if err := c.refresh(ctx); err != nil {
			t.Fatal(err)
		}
		time.Sleep(30 * time.Millisecond)
	}
	if !c.stalled()["abc"] {
		t.Fatal("a download getting nothing should count as stalled")
	}
}

func TestRemovingADownloadTheEngineLostDeletesItsFile(t *testing.T) {
	c, st, _ := restartFixture(t, 0)
	ctx := context.Background()
	record(t, st, "abc", "Frieren - 05.mkv", 0)
	if _, err := st.KeepDownload(ctx, "abc", true); err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(c.dir, "Frieren - 05.mkv")
	if err := os.WriteFile(path, make([]byte, 1024), 0o644); err != nil {
		t.Fatal(err)
	}

	freed, err := c.Remove(ctx, "abc")
	if err != nil || freed != 1<<29 {
		t.Fatalf("freed %d err %v", freed, err)
	}
	if _, err := os.Stat(path); !os.IsNotExist(err) {
		t.Fatal("the file was left on disk while reported as freed")
	}
	if n := remaining(t, st); n != 0 {
		t.Fatalf("%d rows left", n)
	}
}
