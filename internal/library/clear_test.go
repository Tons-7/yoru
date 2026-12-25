package library

import (
	"context"
	"os"
	"testing"

	"yoru/internal/torrent"
)

func TestClearKeepsEveryFileOfAPinnedTorrent(t *testing.T) {
	c, st := newCache(t)
	ctx := context.Background()

	cache(t, st, "pack", 3, 1<<30, true)
	cache(t, st, "pack", 7, 1<<30, false)

	removed, freed, _, err := c.Clear(ctx, false)
	if err != nil {
		t.Fatal(err)
	}
	if removed != 0 || freed != 0 {
		t.Fatalf("cleared %d entries (%d bytes) of a torrent that is playing", removed, freed)
	}

	entries, err := st.CacheEntries(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if len(entries) != 2 {
		t.Fatalf("%d cache entries left, want both files of the pack", len(entries))
	}
}

func TestClearRemovesIdleTorrents(t *testing.T) {
	c, st := newCache(t)
	ctx := context.Background()

	cache(t, st, "idle", 1, 1<<30, false)
	cache(t, st, "idle", 2, 1<<30, false)

	removed, _, _, err := c.Clear(ctx, false)
	if err != nil {
		t.Fatal(err)
	}
	if removed != 1 {
		t.Fatalf("removed %d, want the one torrent counted once", removed)
	}
}

func TestClearSparesADownloadBeingFetched(t *testing.T) {
	c, st := newCache(t)
	ctx := context.Background()
	cacheState(t, st, "ahead", 1, 1<<30, false, false)
	cacheState(t, st, "idle", 2, 1<<30, false, false)
	c.WithClaimed(func(h string) bool { return h == "ahead" })

	if _, _, _, err := c.Clear(ctx, false); err != nil {
		t.Fatal(err)
	}
	entries, err := st.CacheEntries(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if len(entries) != 1 || entries[0].InfoHash != "ahead" {
		t.Fatalf("left %+v, want only the download being fetched", entries)
	}
}

func TestClearCountsWhatCouldNotBeRemoved(t *testing.T) {
	c, st, engine := restartFixture(t, 0)
	c.torrent = torrent.NewClient("http://127.0.0.1:1")
	ctx := context.Background()
	cache(t, st, "pack", 1, 1<<30, false)
	cache(t, st, "pack", 2, 1<<30, false)
	cache(t, st, "single", 1, 1<<30, false)
	cache(t, st, "playing", 1, 1<<30, true)

	removed, freed, failed, err := c.Clear(ctx, false)
	if err != nil || removed != 0 || freed != 0 || failed != 2 {
		t.Fatalf("removed %d, freed %d, failed %d, err %v; want the pack and the single counted once each", removed, freed, failed, err)
	}
	if n := remaining(t, st); n != 4 {
		t.Fatalf("%d records left of 4 with an engine that doesn't answer", n)
	}
	if len(engine.deleted) != 0 {
		t.Fatalf("deleted %v", engine.deleted)
	}
}

func TestAnUnpluggedEpisodesDriveKeepsItsNumbersAndDownloads(t *testing.T) {
	c, st, engine := restartFixture(t, 0)
	ctx := context.Background()
	engine.folder = c.dir
	engine.ids[1] = "abc"
	engine.finished["abc"] = true
	cacheState(t, st, "abc", 0, 3<<30, false, true)
	cacheState(t, st, "lost", 0, 1<<30, false, true)
	if err := st.SetSetting(ctx, "cache.budget_bytes", "1073741824"); err != nil {
		t.Fatal(err)
	}
	if c.Away() {
		t.Fatal("away with the folder in place")
	}
	if err := os.RemoveAll(c.dir); err != nil {
		t.Fatal(err)
	}
	if !c.Away() {
		t.Fatal("not away with the folder gone")
	}

	for range 3 {
		if _, err := c.Sweep(ctx); err != nil {
			t.Fatal(err)
		}
	}
	if !c.MakeRoom(ctx, 1<<30, 99) {
		t.Error("no room for the next episode while the drive is away")
	}
	usage, err := st.CacheUsage(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if usage.Bytes != 4<<30 || len(usage.Entries) != 2 {
		t.Errorf("%d bytes in %d downloads, want the last known 4 GB in 2", usage.Bytes, len(usage.Entries))
	}
	if len(engine.deleted) != 0 {
		t.Errorf("deleted %v while the drive was away", engine.deleted)
	}
}

func TestSweepSparesADownloadBeingFetched(t *testing.T) {
	c, st := newCache(t)
	ctx := context.Background()
	cache(t, st, "ahead", 1, 3<<30, false)
	cache(t, st, "newer", 2, 3<<30, false)
	c.WithClaimed(func(h string) bool { return h == "ahead" })
	if err := st.SetSetting(ctx, "cache.budget_bytes", "1073741824"); err != nil {
		t.Fatal(err)
	}
	if _, err := c.Sweep(ctx); err != nil {
		t.Fatal(err)
	}
	entries, _ := st.CacheEntries(ctx)
	for _, e := range entries {
		if e.InfoHash == "ahead" {
			return
		}
	}
	t.Fatal("the oldest entry was evicted while it was being fetched")
}
