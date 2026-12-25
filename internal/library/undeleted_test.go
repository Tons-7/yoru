package library

import (
	"context"
	"errors"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"slices"
	"testing"
	"time"

	"yoru/internal/store"
	"yoru/internal/torrent"
)

func refusingFixture(t *testing.T) (*Cache, *store.Store, *fakeEngine) {
	t.Helper()
	c, st, engine := ownedFixture(t)
	mux := http.NewServeMux()
	mux.Handle("/", engine.handler())
	refuse := func(w http.ResponseWriter, r *http.Request) {
		http.Error(w, "could not remove", http.StatusInternalServerError)
	}
	mux.HandleFunc("POST /torrents/{id}/delete", refuse)
	mux.HandleFunc("POST /torrents/{id}/files/{file}/delete", refuse)
	srv := httptest.NewServer(mux)
	t.Cleanup(srv.Close)
	c.torrent = torrent.NewClient(srv.URL)
	return c, st, engine
}

func TestADownloadWhoseFilesStayIsNotCalledRemoved(t *testing.T) {
	c, st, engine := refusingFixture(t)
	ctx := context.Background()
	cache(t, st, "stuck", 0, 1<<30, false)
	engine.ids[1] = "stuck"
	engine.finished["stuck"] = true

	if freed, err := c.Remove(ctx, "stuck"); !errors.Is(err, ErrNotDeleted) || freed != 0 {
		t.Errorf("removing freed %d, err %v; want nothing freed and the reason", freed, err)
	}
	if removed, freed, failed, err := c.Clear(ctx, false); !errors.Is(err, ErrNotDeleted) || removed != 0 || freed != 0 || failed != 1 {
		t.Errorf("clearing removed %d, freed %d, failed %d, err %v", removed, freed, failed, err)
	}
	if !hashes(t, st)["stuck"] {
		t.Error("the download is off the list with its files still there")
	}
}

func TestAnEpisodeWhoseFileStaysIsNotCalledRemoved(t *testing.T) {
	c, st, engine := refusingFixture(t)
	engine.ids[1] = "pack"
	packEpisode(t, c, st, 0, 1)
	packEpisode(t, c, st, 1, 2)

	if freed, err := c.RemoveFile(context.Background(), "pack", 0); !errors.Is(err, ErrNotDeleted) || freed != 0 {
		t.Errorf("removing freed %d, err %v; want nothing freed and the reason", freed, err)
	}
	if n := remaining(t, st); n != 2 {
		t.Errorf("%d episodes on record, want both", n)
	}
}

func TestOneUndeletableDownloadDoesNotCostTheOthers(t *testing.T) {
	c, st := newCache(t)
	ctx := context.Background()
	engine := newFakeEngine()
	for i, hash := range []string{"stuck", "old", "new"} {
		cache(t, st, hash, i, 1<<30, false)
		engine.ids[i+1] = hash
	}
	engine.folder = c.dir
	mux := http.NewServeMux()
	mux.Handle("/", engine.handler())
	mux.HandleFunc("POST /torrents/1/delete", func(w http.ResponseWriter, r *http.Request) {
		http.Error(w, "could not remove", http.StatusInternalServerError)
	})
	srv := httptest.NewServer(mux)
	t.Cleanup(srv.Close)
	c.torrent = torrent.NewClient(srv.URL)

	rep := SweepReport{Before: 3 << 30, After: 3 << 30}
	entries, err := st.CacheEntries(ctx)
	if err != nil {
		t.Fatal(err)
	}
	slices.SortFunc(entries, func(a, b store.CacheEntry) int { return a.FileIndex - b.FileIndex })
	c.evictDownTo(ctx, &rep, 1<<30, entries, torrentBytes(entries))
	if left := hashes(t, st); !left["stuck"] || left["old"] || !left["new"] {
		t.Errorf("left %v, report %+v; the newest went to make up for one that can't be deleted", left, rep)
	}
	if rep.Evicted != 1 || rep.Freed != 1<<30 {
		t.Errorf("report %+v, want the one that really went", rep)
	}
}

func TestClearAsksAgainBeforeEachDownload(t *testing.T) {
	c, st, engine := ownedFixture(t)
	ctx := context.Background()
	for i, hash := range []string{"first", "second"} {
		cache(t, st, hash, i, 1<<30, false)
		engine.ids[i+1] = hash
		engine.finished[hash] = true
	}
	mux := http.NewServeMux()
	mux.Handle("/", engine.handler())
	mux.HandleFunc("POST /torrents/{id}/delete", func(w http.ResponseWriter, r *http.Request) {
		for i, hash := range []string{"first", "second"} {
			if r.PathValue("id") != string(rune('1'+i)) {
				if err := st.PinCache(ctx, hash, i, true); err != nil {
					t.Error(err)
				}
			}
		}
		w.Write([]byte(`{}`))
	})
	srv := httptest.NewServer(mux)
	t.Cleanup(srv.Close)
	c.torrent = torrent.NewClient(srv.URL)

	if removed, _, _, err := c.Clear(ctx, false); err != nil || removed != 1 {
		t.Errorf("removed %d, err %v; the other one started playing meanwhile", removed, err)
	}
	if n := remaining(t, st); n != 1 {
		t.Errorf("%d left, want the one that started playing", n)
	}
}

func TestClearFinishedMeasuresFirst(t *testing.T) {
	c, st, engine := ownedFixture(t)
	ctx := context.Background()
	cacheState(t, st, "done", 0, 5, false, false)
	engine.ids[1] = "done"
	engine.finished["done"] = true

	if removed, _, _, err := c.Clear(ctx, true); err != nil || removed != 1 {
		t.Errorf("removed %d, err %v; the download finished since the last measure", removed, err)
	}
}

func TestAskingForADownloadThatIsGoneSaysSo(t *testing.T) {
	c, _, _ := ownedFixture(t)
	ctx := context.Background()
	if err := c.Pause(ctx, "gone"); !errors.Is(err, ErrNotHeld) {
		t.Errorf("pausing: %v", err)
	}
	if err := c.PauseFile(ctx, "gone", 0, false); !errors.Is(err, ErrNotHeld) {
		t.Errorf("resuming an episode: %v", err)
	}
	if err := c.Keep(ctx, "gone", true); !errors.Is(err, ErrGone) {
		t.Errorf("keeping: %v", err)
	}
}

func TestAPlayingEpisodeOfAPackIsNotRemoved(t *testing.T) {
	c, st := newCache(t)
	ctx := context.Background()
	one := packEpisode(t, c, st, 0, 1)
	packEpisode(t, c, st, 1, 2)
	if err := st.PinCache(ctx, "pack", 0, true); err != nil {
		t.Fatal(err)
	}
	if freed, err := c.RemoveFile(ctx, "pack", 0); !errors.Is(err, ErrPlaying) || freed != 0 {
		t.Errorf("freed %d, err %v; want it refused while it plays", freed, err)
	}
	if !fileExists(one) || remaining(t, st) != 2 {
		t.Error("the playing episode lost its file or its record")
	}
}

func TestAutoDeleteTakesAWatchedEpisodeOutOfAPackStillDownloading(t *testing.T) {
	c, st := newCache(t)
	ctx := context.Background()
	if err := st.SetSetting(ctx, "cache.autodelete", "now"); err != nil {
		t.Fatal(err)
	}
	one, two := packEpisode(t, c, st, 0, 1), packEpisode(t, c, st, 1, 2)
	if err := st.SetCacheBytes(ctx, "pack", 1, 5, false); err != nil {
		t.Fatal(err)
	}
	c.WithClaimed(func(h string) bool { return h == "pack" })
	if _, err := st.MarkWatched(ctx, 7, 1); err != nil {
		t.Fatal(err)
	}
	if n, err := c.AutoDelete(ctx, 7); err != nil || n != 1 || fileExists(one) || !fileExists(two) {
		t.Fatalf("removed %d (err %v), episode 1 on disk %v, episode 2 %v", n, err, fileExists(one), fileExists(two))
	}

	if _, err := st.MarkWatched(ctx, 7, 2); err != nil {
		t.Fatal(err)
	}
	if n, _ := c.AutoDelete(ctx, 7); n != 0 || !fileExists(two) {
		t.Errorf("removed %d; episode 2 is still being fetched", n)
	}
}

func TestAFinishedCopyMissingFromTheEngineKeepsItsRecord(t *testing.T) {
	c, st, engine := restartFixture(t, 0)
	engine.ids[9] = "other"
	record(t, st, "whole", "Show - 01.mkv", 0)
	record(t, st, "half", "Show - 02.mkv", 0)
	if err := st.SetCacheBytes(context.Background(), "whole", 0, 1<<30, true); err != nil {
		t.Fatal(err)
	}
	writeVideo(t, c, "Show - 01.mkv")
	writeVideo(t, c, "Show - 02.mkv")

	passes(t, c, 3)
	if left := hashes(t, st); !left["whole"] || left["half"] {
		t.Errorf("on record %v; want the finished copy alone", left)
	}
}

func TestRemovingALostPackLeavesFilesOfYourOwn(t *testing.T) {
	c, st, _ := ownedFixture(t)
	one, two := packEpisode(t, c, st, 0, 1), packEpisode(t, c, st, 1, 2)
	mine := writeVideo(t, c, "Pack", "mine.ass")
	inner := filepath.Join(c.dir, "Pack", "Empty")
	if err := os.MkdirAll(inner, 0o755); err != nil {
		t.Fatal(err)
	}

	if err := c.evict(context.Background(), store.CacheEntry{InfoHash: "pack"}); err != nil {
		t.Fatal(err)
	}
	if fileExists(one) || fileExists(two) || fileExists(inner) {
		t.Error("the pack's own files or an empty folder stayed")
	}
	if !fileExists(mine) {
		t.Error("a file that isn't part of the pack was deleted")
	}

	packEpisode(t, c, st, 0, 1)
	if err := os.Remove(mine); err != nil {
		t.Fatal(err)
	}
	if err := c.evict(context.Background(), store.CacheEntry{InfoHash: "pack"}); err != nil {
		t.Fatal(err)
	}
	if fileExists(filepath.Join(c.dir, "Pack")) {
		t.Error("the pack's empty folder stayed")
	}
}

func TestPreviewPicturesGoWithTheirDownloadOrWithAge(t *testing.T) {
	c, st := newCache(t)
	cache(t, st, goodHash, 0, 1<<30, false)
	for _, tc := range []struct {
		name string
		age  time.Duration
		stay bool
	}{
		{goodHash + "-0", 90 * 24 * time.Hour, true},
		{otherHash + "-0", 2 * time.Hour, false},
		{thirdHash + "-0", time.Minute, true},
		{"0123456789abcde7", 24 * time.Hour, true},
		{"0123456789abcde8", 31 * 24 * time.Hour, false},
	} {
		dir := filepath.Join(c.dir, "thumbs", tc.name)
		if err := os.MkdirAll(dir, 0o755); err != nil {
			t.Fatal(err)
		}
		at := time.Now().Add(-tc.age)
		if err := os.Chtimes(dir, at, at); err != nil {
			t.Fatal(err)
		}
		c.pruneThumbs(context.Background())
		if fileExists(dir) != tc.stay {
			t.Errorf("%s, %s old: on disk %v, want %v", tc.name, tc.age, !tc.stay, tc.stay)
		}
	}
}

func TestTidyingLeavesAReplacedReleaseBeingFetched(t *testing.T) {
	d, st, engine := workerQueueWith(t)
	ctx := context.Background()
	if err := st.RecordTorrent(ctx, store.TorrentRecord{InfoHash: otherHash, EngineID: 98, Name: "[Other] Show - 01.mkv",
		AnimeID: 1, EpKey: "1", FilePath: "Show - 01.mkv", TotalSize: 100}); err != nil {
		t.Fatal(err)
	}
	if err := st.SetCacheBytes(ctx, otherHash, 0, 100, true); err != nil {
		t.Fatal(err)
	}
	c := NewCache(st, d.prefetch.torrent, t.TempDir(), discard())
	claimed := true
	c.WithClaimed(func(h string) bool { return claimed && h == goodHash })
	if _, err := c.Sweep(ctx); err != nil {
		t.Fatal(err)
	}
	if engine.wasDeleted(goodHash) {
		t.Fatal("deleted a release another episode is downloading from")
	}
	claimed = false
	if _, err := c.Sweep(ctx); err != nil {
		t.Fatal(err)
	}
	if !engine.wasDeleted(goodHash) {
		t.Error("the replaced release stayed once nothing fetched from it")
	}
}

func TestAJustFinishedCopyWaitsForItsReplacement(t *testing.T) {
	d, st, engine := workerQueueWith(t)
	ctx := context.Background()
	if err := st.SetCacheBytes(ctx, goodHash, 0, 0, false); err != nil {
		t.Fatal(err)
	}
	if err := st.RecordTorrent(ctx, store.TorrentRecord{InfoHash: otherHash, EngineID: 98, Name: "[Other] Show - 01.mkv",
		AnimeID: 1, EpKey: "1", FilePath: "Show - 01.mkv", TotalSize: 100}); err != nil {
		t.Fatal(err)
	}
	dropSuperseded(ctx, st, d.prefetch.torrent, discard(), 1, "1", nil)
	if engine.wasDeleted(goodHash) {
		t.Error("a copy that finished since the last measure went before its replacement arrived")
	}
}

func TestNoRoomIsMadeByADownloadThatStays(t *testing.T) {
	c, st, engine := refusingFixture(t)
	ctx := context.Background()
	spare(t, st, "stuck", 1, 9, 1)
	engine.ids[1] = "stuck"
	engine.finished["stuck"] = true
	if _, err := st.MarkWatched(ctx, 9, 1); err != nil {
		t.Fatal(err)
	}
	if err := st.SetSetting(ctx, "cache.budget_bytes", "1073741824"); err != nil {
		t.Fatal(err)
	}
	if c.MakeRoom(ctx, 1<<30, 7) {
		t.Error("room was reported though nothing could be deleted")
	}
	if !hashes(t, st)["stuck"] {
		t.Error("the download is off the list with its files still there")
	}
}
