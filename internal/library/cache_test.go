package library

import (
	"context"
	"fmt"
	"io"
	"log/slog"
	"os"
	"path/filepath"
	"slices"
	"testing"
	"time"

	"yoru/internal/db"
	"yoru/internal/store"
)

func entry(hash string, bytes int64, lastPlayed int64, pinned, protected bool) store.CacheEntry {
	return store.CacheEntry{
		InfoHash: hash, Bytes: bytes, LastPlayed: lastPlayed,
		Pinned: pinned, Protected: protected, Complete: true,
	}
}

func TestEvictionOrderNeverOffersPinned(t *testing.T) {
	got := evictionOrder([]store.CacheEntry{
		entry("pinned", 1<<30, 100, true, false),
		entry("old", 1<<30, 50, false, false),
	}, nil, episodeRef{})

	if len(got) != 1 || got[0].InfoHash != "old" {
		t.Fatalf("order = %+v", got)
	}
}

func TestEvictionOrderIsOldestFirst(t *testing.T) {
	got := evictionOrder([]store.CacheEntry{
		entry("newest", 1<<30, 300, false, false),
		entry("oldest", 1<<30, 100, false, false),
		entry("middle", 1<<30, 200, false, false),
	}, nil, episodeRef{})

	want := []string{"oldest", "middle", "newest"}
	for i, w := range want {
		if got[i].InfoHash != w {
			t.Fatalf("position %d = %q, want %q", i, got[i].InfoHash, w)
		}
	}
}

func TestProtectedEntriesAreSacrificedLast(t *testing.T) {
	got := evictionOrder([]store.CacheEntry{
		entry("watching-old", 1<<30, 10, false, true),
		entry("finished-new", 1<<30, 900, false, false),
	}, nil, episodeRef{})

	if len(got) != 2 {
		t.Fatalf("got %d candidates", len(got))
	}
	if got[0].InfoHash != "finished-new" {
		t.Fatalf("first candidate = %q; an in-progress show should outlive a finished one", got[0].InfoHash)
	}
	if got[1].InfoHash != "watching-old" {
		t.Fatalf("protected entry missing from the order: %+v", got)
	}
}

func TestEvictionOrderEmptyAndAllPinned(t *testing.T) {
	if got := evictionOrder(nil, nil, episodeRef{}); len(got) != 0 {
		t.Fatalf("got %d candidates from nothing", len(got))
	}

	allPinned := []store.CacheEntry{
		entry("a", 1<<30, 1, true, false),
		entry("b", 1<<30, 2, true, true),
	}
	if got := evictionOrder(allPinned, nil, episodeRef{}); len(got) != 0 {
		t.Fatalf("got %d candidates when everything is pinned", len(got))
	}
}

func TestPinCoversEverySiblingOfTheSameTorrent(t *testing.T) {
	playing := entry("batch", 1<<30, 900, true, false)
	playing.FileIndex = 3
	idle := entry("batch", 1<<30, 10, false, false)
	idle.FileIndex = 7

	if got := evictionOrder([]store.CacheEntry{playing, idle}, nil, episodeRef{}); len(got) != 0 {
		t.Fatalf("offered %+v from a torrent with a file playing", got)
	}
}

func newCache(t *testing.T) (*Cache, *store.Store) {
	t.Helper()

	conn, err := db.Open(filepath.Join(t.TempDir(), "test.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { conn.Close() })
	if err := conn.Migrate(); err != nil {
		t.Fatal(err)
	}

	st := store.New(conn)
	return NewCache(st, nil, t.TempDir(), slog.New(slog.NewTextHandler(io.Discard, nil))), st
}

func cache(t *testing.T, s *store.Store, hash string, index int, bytes int64, pinned bool) {
	t.Helper()
	cacheState(t, s, hash, index, bytes, pinned, true)
}

func cacheState(t *testing.T, s *store.Store, hash string, index int, bytes int64, pinned, complete bool) {
	t.Helper()

	ctx := context.Background()
	if err := s.RecordTorrent(ctx, store.TorrentRecord{
		InfoHash: hash, EngineID: index, Name: hash,
		FileIndex: index, FilePath: hash, TotalSize: bytes,
	}); err != nil {
		t.Fatal(err)
	}
	if err := s.SetCacheBytes(ctx, hash, index, bytes, complete); err != nil {
		t.Fatal(err)
	}
	if err := s.PinCache(ctx, hash, index, pinned); err != nil {
		t.Fatal(err)
	}
}

func TestSweepCountsATorrentOnce(t *testing.T) {
	c, st := newCache(t)
	ctx := context.Background()

	cache(t, st, "batch", 1, 3<<30, false)
	cache(t, st, "batch", 2, 3<<30, false)
	cache(t, st, "keep", 3, 2<<30, true)
	if err := st.SetSetting(ctx, "cache.budget_bytes", "5368709120"); err != nil {
		t.Fatal(err)
	}

	rep, err := c.Sweep(ctx)
	if err != nil {
		t.Fatal(err)
	}

	if rep.Evicted != 1 {
		t.Fatalf("evicted %d torrents; the batch is a single deletion", rep.Evicted)
	}
	if rep.Freed != 6<<30 {
		t.Fatalf("freed %d bytes, want %d: both files of the batch are gone", rep.Freed, int64(6)<<30)
	}
	if rep.After > rep.Budget {
		t.Fatalf("finished at %d over a budget of %d", rep.After, rep.Budget)
	}

	left, err := st.CacheEntries(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if len(left) != 1 || left[0].InfoHash != "keep" {
		t.Fatalf("remaining entries = %+v, want only keep", left)
	}
}

func TestEvictionOrderNeverOffersAnUnfinishedDownload(t *testing.T) {
	downloading := entry("downloading", 8<<30, 0, false, false)
	downloading.Complete = false

	got := evictionOrder([]store.CacheEntry{downloading, entry("watched", 1<<30, 500, false, false)}, nil, episodeRef{})
	if len(got) != 1 || got[0].InfoHash != "watched" {
		t.Fatalf("order = %+v, want only the finished download", got)
	}
}

func TestEvictionOrderOffersAStalledDownload(t *testing.T) {
	stuck := entry("stuck", 8<<30, 0, false, false)
	stuck.Complete = false

	got := evictionOrder([]store.CacheEntry{stuck}, map[string]bool{"stuck": true}, episodeRef{})
	if len(got) != 1 || got[0].InfoHash != "stuck" {
		t.Fatalf("order = %+v, want the stalled download offered", got)
	}
}

func TestEvictionOrderSparesEverySiblingOfAnUnfinishedTorrent(t *testing.T) {
	first := entry("batch", 4<<30, 10, false, false)
	second := entry("batch", 4<<30, 20, false, false)
	second.Complete = false

	if got := evictionOrder([]store.CacheEntry{first, second}, nil, episodeRef{}); len(got) != 0 {
		t.Fatalf("order = %+v, want nothing evictable", got)
	}
}

func TestEvictionOrderNeverOffersKept(t *testing.T) {
	kept := entry("kept", 1<<30, 10, false, false)
	kept.Kept = true

	got := evictionOrder([]store.CacheEntry{kept, entry("cached", 1<<30, 500, false, false)}, nil, episodeRef{})
	if len(got) != 1 || got[0].InfoHash != "cached" {
		t.Fatalf("order = %+v, want only the cached entry", got)
	}
}

func TestSweepLeavesTheCacheAloneWhenAKeptPackFillsTheBudget(t *testing.T) {
	c, st := newCache(t)
	ctx := context.Background()
	cache(t, st, "pack", 0, 1<<30, false)
	cache(t, st, "pack", 1, 6<<30, false)
	if _, err := st.KeepFile(ctx, "pack", 0, true); err != nil {
		t.Fatal(err)
	}
	cache(t, st, "next", 2, 1<<30, false)
	if err := st.SetSetting(ctx, "cache.budget_bytes", "5368709120"); err != nil {
		t.Fatal(err)
	}
	rep, err := c.Sweep(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if rep.Evicted != 0 {
		t.Errorf("evicted %d although nothing it may evict brings the cache under budget", rep.Evicted)
	}
}

func TestSweepSparesADownloadStillArriving(t *testing.T) {
	c, st := newCache(t)
	ctx := context.Background()

	cacheState(t, st, "downloading", 1, 6<<30, false, false)
	cache(t, st, "watched", 2, 3<<30, false)
	if err := st.SetSetting(ctx, "cache.budget_bytes", "5368709120"); err != nil {
		t.Fatal(err)
	}

	rep, err := c.Sweep(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if rep.Evicted != 1 || rep.Freed != 3<<30 {
		t.Errorf("evicted %d freeing %d; only the finished download should go", rep.Evicted, rep.Freed)
	}

	left, err := st.CacheEntries(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if len(left) != 1 || left[0].InfoHash != "downloading" {
		t.Fatalf("remaining = %+v, want the download still in progress", left)
	}
	if rep.After <= rep.Budget {
		t.Errorf("after = %d, expected to stay over the %d budget", rep.After, rep.Budget)
	}
}

func TestSweepNeverEvictsKeptDownloads(t *testing.T) {
	c, st := newCache(t)
	ctx := context.Background()

	cache(t, st, "kept", 1, 6<<30, false)
	cache(t, st, "cached", 2, 3<<30, false)
	if _, err := st.KeepDownload(ctx, "kept", true); err != nil {
		t.Fatal(err)
	}
	if err := st.SetSetting(ctx, "cache.budget_bytes", "5368709120"); err != nil {
		t.Fatal(err)
	}

	rep, err := c.Sweep(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if rep.Before != 3<<30 {
		t.Errorf("usage = %d, want the cached 3 GiB only", rep.Before)
	}
	if rep.Evicted != 0 {
		t.Fatalf("evicted %d with the cache under budget", rep.Evicted)
	}

	cache(t, st, "cached-too", 3, 3<<30, false)
	rep, err = c.Sweep(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if rep.Evicted != 1 || rep.After > rep.Budget {
		t.Fatalf("evicted %d, finished at %d of %d", rep.Evicted, rep.After, rep.Budget)
	}
	left, _ := st.CacheEntries(ctx)
	var keptLeft bool
	for _, e := range left {
		keptLeft = keptLeft || e.InfoHash == "kept"
	}
	if !keptLeft {
		t.Fatalf("the kept download was evicted: %+v", left)
	}
}

func episode(t *testing.T, s *store.Store, hash string, index, animeID, ep int) {
	t.Helper()
	ctx := context.Background()
	if err := s.RecordTorrent(ctx, store.TorrentRecord{
		InfoHash: hash, EngineID: index, Name: hash, AnimeID: animeID, EpKey: fmt.Sprint(ep),
		FileIndex: index, FilePath: hash, TotalSize: 1 << 30,
	}); err != nil {
		t.Fatal(err)
	}
	if err := s.SetCacheBytes(ctx, hash, index, 1<<30, true); err != nil {
		t.Fatal(err)
	}
}

func hashes(t *testing.T, s *store.Store) map[string]bool {
	t.Helper()
	entries, err := s.CacheEntries(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	out := map[string]bool{}
	for _, e := range entries {
		out[e.InfoHash] = true
	}
	return out
}

func TestAutoDeleteIsOffByDefault(t *testing.T) {
	c, st := newCache(t)
	ctx := context.Background()
	episode(t, st, "ep1", 1, 7, 1)
	if _, err := st.MarkWatched(ctx, 7, 1); err != nil {
		t.Fatal(err)
	}

	if n, err := c.AutoDelete(ctx, 7); err != nil || n != 0 {
		t.Fatalf("removed %d (err %v) with auto-delete off", n, err)
	}
}

func TestAutoDeleteNowTakesOnlyWatchedCachedEpisodes(t *testing.T) {
	c, st := newCache(t)
	ctx := context.Background()
	if err := st.SetSetting(ctx, "cache.autodelete", "now"); err != nil {
		t.Fatal(err)
	}

	episode(t, st, "seen", 1, 7, 1)
	episode(t, st, "playing", 2, 7, 2)
	episode(t, st, "kept", 3, 7, 3)
	episode(t, st, "unseen", 4, 7, 4)
	if _, err := st.MarkWatched(ctx, 7, 3); err != nil {
		t.Fatal(err)
	}
	if err := st.PinCache(ctx, "playing", 2, true); err != nil {
		t.Fatal(err)
	}
	if _, err := st.KeepDownload(ctx, "kept", true); err != nil {
		t.Fatal(err)
	}

	if n, err := c.AutoDelete(ctx, 7); err != nil || n != 1 {
		t.Fatalf("removed %d (err %v), want just the watched cached one", n, err)
	}
	left := hashes(t, st)
	if left["seen"] || !left["playing"] || !left["kept"] || !left["unseen"] {
		t.Fatalf("left = %v", left)
	}

	if err := st.SetSetting(ctx, "cache.autodelete_downloads", "true"); err != nil {
		t.Fatal(err)
	}
	if n, _ := c.AutoDelete(ctx, 7); n != 1 {
		t.Fatalf("removed %d, want the kept one", n)
	}
	if left := hashes(t, st); left["kept"] || !left["playing"] {
		t.Fatalf("left = %v", left)
	}
}

func TestTidyCatchesUpOnAnEpisodeThatWasStillDownloading(t *testing.T) {
	c, st := newCache(t)
	ctx := context.Background()
	if err := st.SetSetting(ctx, "cache.autodelete", "now"); err != nil {
		t.Fatal(err)
	}
	downloading := true
	c.WithClaimed(func(hash string) bool { return downloading && hash == "busy" })
	episode(t, st, "busy", 1, 7, 1)
	if _, err := st.MarkWatched(ctx, 7, 1); err != nil {
		t.Fatal(err)
	}

	if n, _ := c.AutoDelete(ctx, 7); n != 0 {
		t.Fatalf("removed %d while it still downloads", n)
	}
	if _, err := c.Tidy(ctx); err != nil {
		t.Fatal(err)
	}
	if !hashes(t, st)["busy"] {
		t.Fatal("tidy took it while it still downloads")
	}

	downloading = false
	if _, err := c.Tidy(ctx); err != nil {
		t.Fatal(err)
	}
	if hashes(t, st)["busy"] {
		t.Fatal("tidy left the watched episode once its download was done")
	}
}

func TestKeepingWhatIsAlreadyWatchedBeforeTurningOn(t *testing.T) {
	c, st := newCache(t)
	ctx := context.Background()
	episode(t, st, "one", 1, 7, 1)
	episode(t, st, "two", 2, 7, 2)
	episode(t, st, "three", 3, 7, 3)
	for _, ep := range []int{1, 2} {
		if _, err := st.MarkWatched(ctx, 7, ep); err != nil {
			t.Fatal(err)
		}
	}

	if going, err := c.WatchedToGo(ctx, "now"); err != nil || len(going) != 2 {
		t.Fatalf("would take %d (err %v), want the two watched", len(going), err)
	}
	if going, _ := c.WatchedToGo(ctx, "keep2"); len(going) != 0 {
		t.Fatalf("after two more would take %d, want none yet", len(going))
	}
	if n, _, err := c.KeepWatched(ctx, "now"); err != nil || n != 2 {
		t.Fatalf("kept %d (err %v), want 2", n, err)
	}
	if err := st.SetSetting(ctx, "cache.autodelete", "now"); err != nil {
		t.Fatal(err)
	}
	if n, err := c.AutoDelete(ctx, 0); err != nil || n != 0 {
		t.Fatalf("removed %d (err %v), want the kept ones left", n, err)
	}

	if _, err := st.MarkWatched(ctx, 7, 3); err != nil {
		t.Fatal(err)
	}
	if n, _ := c.AutoDelete(ctx, 0); n != 1 {
		t.Fatalf("removed %d, want the newly watched one", n)
	}
	if left := hashes(t, st); !left["one"] || !left["two"] || left["three"] {
		t.Fatalf("left = %v", left)
	}
}

func TestKeepingWhenKeptOnesWouldGoToo(t *testing.T) {
	c, st := newCache(t)
	ctx := context.Background()
	if err := st.SetSetting(ctx, "cache.autodelete_downloads", "true"); err != nil {
		t.Fatal(err)
	}
	episode(t, st, "kept", 1, 7, 1)
	episode(t, st, "plain", 2, 7, 2)
	for _, ep := range []int{1, 2} {
		if _, err := st.MarkWatched(ctx, 7, ep); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := st.KeepDownload(ctx, "kept", true); err != nil {
		t.Fatal(err)
	}

	n, keptStay, err := c.KeepWatched(ctx, "now")
	if err != nil || n != 1 || !keptStay {
		t.Fatalf("kept %d, keptStay %v (err %v); want the plain one kept and kept ones saved too", n, keptStay, err)
	}
	if v, _ := st.Setting(ctx, "cache.autodelete_downloads"); v != "false" {
		t.Fatalf("also delete kept = %q, want it off so the kept ones stay", v)
	}
	if err := st.SetSetting(ctx, "cache.autodelete", "now"); err != nil {
		t.Fatal(err)
	}
	if n, _ := c.AutoDelete(ctx, 0); n != 0 {
		t.Fatalf("removed %d after Keep them", n)
	}
}

func TestKeepThemHoldsWhenAlsoDeleteKeptWasLeftOn(t *testing.T) {
	c, st := newCache(t)
	ctx := context.Background()
	if err := st.SetSetting(ctx, "cache.autodelete_downloads", "true"); err != nil {
		t.Fatal(err)
	}
	if err := st.SetAnimePref(ctx, 8, "cache.autodelete_downloads", "true"); err != nil {
		t.Fatal(err)
	}
	episode(t, st, "one", 1, 7, 1)
	episode(t, st, "two", 2, 8, 1)
	for _, show := range []int{7, 8} {
		if _, err := st.MarkWatched(ctx, show, 1); err != nil {
			t.Fatal(err)
		}
	}

	n, stay, err := c.KeepWatched(ctx, "now")
	if err != nil || n != 2 || !stay {
		t.Fatalf("kept %d, stay %v (err %v)", n, stay, err)
	}
	if err := st.SetSetting(ctx, "cache.autodelete", "now"); err != nil {
		t.Fatal(err)
	}
	if n, _ := c.AutoDelete(ctx, 0); n != 0 {
		t.Fatalf("removed %d right after Keep them", n)
	}
}

func TestWatchedToGoFollowsAShowsOwnSetting(t *testing.T) {
	c, st := newCache(t)
	ctx := context.Background()
	episode(t, st, "follows", 1, 7, 1)
	episode(t, st, "own", 2, 8, 1)
	for _, show := range []int{7, 8} {
		if _, err := st.MarkWatched(ctx, show, 1); err != nil {
			t.Fatal(err)
		}
	}
	if err := st.SetAnimePref(ctx, 8, "cache.autodelete", "off"); err != nil {
		t.Fatal(err)
	}

	going, err := c.WatchedToGo(ctx, "now")
	if err != nil || len(going) != 1 || going[0].InfoHash != "follows" {
		t.Fatalf("would take %v (err %v), want only the show that follows the global setting", going, err)
	}
	if n, _, _ := c.KeepWatched(ctx, "now"); n != 1 {
		t.Fatalf("kept %d, want just that one", n)
	}
	if entries, _ := st.CacheEntries(ctx); slices.ContainsFunc(entries, func(e store.CacheEntry) bool { return e.InfoHash == "own" && e.Kept }) {
		t.Fatal("Keep them marked an episode of a show that never auto-deletes")
	}
}

func TestAutoDeleteWaitsOutAnUndo(t *testing.T) {
	c, st := newCache(t)
	ctx := context.Background()
	if err := st.SetSetting(ctx, "cache.autodelete", "now"); err != nil {
		t.Fatal(err)
	}
	episode(t, st, "seen", 1, 7, 1)
	if _, err := st.MarkWatched(ctx, 7, 1); err != nil {
		t.Fatal(err)
	}

	c.HoldAutoDelete(7, time.Second)
	if n, err := c.AutoDelete(ctx, 0); err != nil || n != 0 {
		t.Fatalf("removed %d (err %v) while the mark can still be undone", n, err)
	}
	time.Sleep(1100 * time.Millisecond)
	if n, err := c.AutoDelete(ctx, 0); err != nil || n != 1 {
		t.Fatalf("removed %d (err %v), want the watched one once the undo is over", n, err)
	}
}

func TestAutoDeleteKeep2WaitsForTwoMore(t *testing.T) {
	c, st := newCache(t)
	ctx := context.Background()
	if err := st.SetSetting(ctx, "cache.autodelete", "keep2"); err != nil {
		t.Fatal(err)
	}
	for ep := 1; ep <= 4; ep++ {
		episode(t, st, fmt.Sprintf("ep%d", ep), ep, 7, ep)
	}

	if _, err := st.MarkWatched(ctx, 7, 2); err != nil {
		t.Fatal(err)
	}
	if n, _ := c.AutoDelete(ctx, 7); n != 0 {
		t.Fatalf("removed %d after two watched; episode 1 needs 2 and 3", n)
	}

	if _, err := st.MarkWatched(ctx, 7, 3); err != nil {
		t.Fatal(err)
	}
	if n, _ := c.AutoDelete(ctx, 7); n != 1 {
		t.Fatalf("removed %d after three watched, want episode 1", n)
	}
	left := hashes(t, st)
	if left["ep1"] || !left["ep2"] || !left["ep3"] || !left["ep4"] {
		t.Fatalf("left = %v", left)
	}
}

func TestAutoDeleteSparesAnEpisodeGoneBackTo(t *testing.T) {
	c, st := newCache(t)
	ctx := context.Background()
	if err := st.SetSetting(ctx, "cache.autodelete", "keep2"); err != nil {
		t.Fatal(err)
	}
	if _, err := st.MarkWatched(ctx, 7, 6); err != nil {
		t.Fatal(err)
	}
	episode(t, st, "ep1", 1, 7, 1)
	if _, err := st.SavePlayback(ctx, store.PlaybackState{
		AnimeID: 7, EpKey: "1", Position: 30, Duration: 1400, Played: 30,
	}); err != nil {
		t.Fatal(err)
	}

	if n, _ := c.AutoDelete(ctx, 7); n != 0 {
		t.Fatalf("removed %d: the episode being rewatched was deleted", n)
	}
}

func packEpisode(t *testing.T, c *Cache, s *store.Store, index, ep int) string {
	t.Helper()
	rel := filepath.Join("Pack", fmt.Sprintf("ep%02d.mkv", ep))
	if err := s.RecordTorrent(context.Background(), store.TorrentRecord{
		InfoHash: "pack", EngineID: 1, Name: "Pack", AnimeID: 7, EpKey: fmt.Sprint(ep),
		FileIndex: index, FilePath: filepath.ToSlash(rel), TotalSize: 1 << 30,
	}); err != nil {
		t.Fatal(err)
	}
	if err := s.SetCacheBytes(context.Background(), "pack", index, 1<<30, true); err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(c.dir, rel)
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte("video"), 0o644); err != nil {
		t.Fatal(err)
	}
	return path
}

func fileExists(path string) bool {
	_, err := os.Stat(path)
	return err == nil
}

func TestAutoDeleteTakesWatchedEpisodesOutOfABatch(t *testing.T) {
	c, st := newCache(t)
	ctx := context.Background()
	if err := st.SetSetting(ctx, "cache.autodelete", "now"); err != nil {
		t.Fatal(err)
	}
	one := packEpisode(t, c, st, 0, 1)
	two := packEpisode(t, c, st, 1, 2)
	if _, err := st.MarkWatched(ctx, 7, 1); err != nil {
		t.Fatal(err)
	}

	if n, err := c.AutoDelete(ctx, 7); err != nil || n != 1 {
		t.Fatalf("removed %d (err %v); episode 1 is watched though episode 2 of the batch is not", n, err)
	}
	if fileExists(one) || !fileExists(two) {
		t.Fatalf("on disk: episode 1 %v, episode 2 %v; want only episode 2 left", fileExists(one), fileExists(two))
	}
	if files, _ := st.DownloadFiles(ctx, "pack"); len(files) != 1 || files[0].EpKey != "2" {
		t.Fatalf("download files = %+v, want episode 2 alone", files)
	}

	if _, err := st.MarkWatched(ctx, 7, 2); err != nil {
		t.Fatal(err)
	}
	if n, _ := c.AutoDelete(ctx, 7); n != 1 {
		t.Fatalf("removed %d once both are watched", n)
	}
	if hashes(t, st)["pack"] {
		t.Fatal("the batch is still there with every episode watched")
	}
}

func TestAutoDeleteKeep2InsideABatch(t *testing.T) {
	c, st := newCache(t)
	ctx := context.Background()
	if err := st.SetSetting(ctx, "cache.autodelete", "keep2"); err != nil {
		t.Fatal(err)
	}
	var paths []string
	for ep := 1; ep <= 5; ep++ {
		paths = append(paths, packEpisode(t, c, st, ep-1, ep))
	}
	for ep := 1; ep <= 3; ep++ {
		if _, err := st.MarkWatched(ctx, 7, ep); err != nil {
			t.Fatal(err)
		}
	}

	if n, _ := c.AutoDelete(ctx, 7); n != 1 {
		t.Fatalf("removed %d after three watched, want episode 1", n)
	}
	for i, want := range []bool{false, true, true, true, true} {
		if fileExists(paths[i]) != want {
			t.Errorf("episode %d on disk = %v, want %v", i+1, !want, want)
		}
	}
}

func TestAutoDeleteKeptBatchFollowsTheDownloadsSwitch(t *testing.T) {
	c, st := newCache(t)
	ctx := context.Background()
	if err := st.SetSetting(ctx, "cache.autodelete", "now"); err != nil {
		t.Fatal(err)
	}
	one := packEpisode(t, c, st, 0, 1)
	two := packEpisode(t, c, st, 1, 2)
	if _, err := st.KeepDownload(ctx, "pack", true); err != nil {
		t.Fatal(err)
	}
	if _, err := st.MarkWatched(ctx, 7, 1); err != nil {
		t.Fatal(err)
	}

	if n, _ := c.AutoDelete(ctx, 7); n != 0 || !fileExists(one) {
		t.Fatalf("removed %d from a kept batch with downloads spared", n)
	}

	if err := st.SetSetting(ctx, "cache.autodelete_downloads", "true"); err != nil {
		t.Fatal(err)
	}
	if n, _ := c.AutoDelete(ctx, 7); n != 1 || fileExists(one) || !fileExists(two) {
		t.Fatalf("removed %d; episode 1 on disk %v, episode 2 %v; want the watched kept episode gone", n, fileExists(one), fileExists(two))
	}
}

func TestAutoDeleteLeavesAPlayingBatchEpisode(t *testing.T) {
	c, st := newCache(t)
	ctx := context.Background()
	if err := st.SetSetting(ctx, "cache.autodelete", "now"); err != nil {
		t.Fatal(err)
	}
	one := packEpisode(t, c, st, 0, 1)
	two := packEpisode(t, c, st, 1, 2)
	for ep := 1; ep <= 2; ep++ {
		if _, err := st.MarkWatched(ctx, 7, ep); err != nil {
			t.Fatal(err)
		}
	}
	if err := st.PinCache(ctx, "pack", 1, true); err != nil {
		t.Fatal(err)
	}

	if n, _ := c.AutoDelete(ctx, 7); n != 1 || fileExists(one) || !fileExists(two) {
		t.Fatalf("removed %d; episode 1 on disk %v, the playing episode 2 %v", n, fileExists(one), fileExists(two))
	}
}

func spare(t *testing.T, s *store.Store, hash string, index, animeID, ep int) {
	t.Helper()
	episode(t, s, hash, index, animeID, ep)
	if err := s.PinCache(context.Background(), hash, index, false); err != nil {
		t.Fatal(err)
	}
}

func TestMakeRoomEvictsOlderEpisodesNotTheOnesAhead(t *testing.T) {
	c, st := newCache(t)
	ctx := context.Background()
	spare(t, st, "other", 1, 9, 1)
	spare(t, st, "seen", 2, 7, 1)
	spare(t, st, "ahead", 3, 7, 3)
	for _, show := range []int{7, 9} {
		if _, err := st.MarkWatched(ctx, show, 1); err != nil {
			t.Fatal(err)
		}
	}
	if err := st.SetSetting(ctx, "cache.budget_bytes", fmt.Sprint(3<<30)); err != nil {
		t.Fatal(err)
	}

	if !c.MakeRoom(ctx, 2<<30, 7) {
		t.Fatal("two older episodes could go, yet no room was made")
	}
	if left := hashes(t, st); left["other"] || left["seen"] || !left["ahead"] {
		t.Fatalf("left = %v, want only the unwatched episode ahead", left)
	}
}

func TestMakeRoomEvictsNothingWhenItCannotBeEnough(t *testing.T) {
	c, st := newCache(t)
	ctx := context.Background()
	spare(t, st, "other", 1, 9, 1)
	spare(t, st, "ahead", 2, 7, 3)
	if err := st.SetSetting(ctx, "cache.budget_bytes", fmt.Sprint(2<<30)); err != nil {
		t.Fatal(err)
	}

	if c.MakeRoom(ctx, 2<<30, 7) {
		t.Fatal("reported room that the one spare episode cannot give")
	}
	if left := hashes(t, st); !left["other"] || !left["ahead"] {
		t.Fatalf("left = %v, want nothing evicted", left)
	}
}

func TestMakeRoomLeavesACacheWithSpaceAlone(t *testing.T) {
	c, st := newCache(t)
	ctx := context.Background()
	spare(t, st, "other", 1, 9, 1)
	if err := st.SetSetting(ctx, "cache.budget_bytes", fmt.Sprint(5<<30)); err != nil {
		t.Fatal(err)
	}

	if !c.MakeRoom(ctx, 1<<30, 7) || !hashes(t, st)["other"] {
		t.Fatal("a cache with space evicted, or refused")
	}
}
