package library

import (
	"context"
	"errors"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"runtime"
	"sync/atomic"
	"testing"
	"time"

	"yoru/internal/indexer"
	"yoru/internal/score"
	"yoru/internal/store"
	"yoru/internal/torrent"
)

type flakyIndexer struct {
	down     *atomic.Bool
	searches *atomic.Int32
	results  []indexer.Torrent
}

func (flakyIndexer) Name() string { return "nyaa" }
func (f flakyIndexer) Search(context.Context, indexer.Query) ([]indexer.Torrent, error) {
	f.searches.Add(1)
	if f.down.Load() {
		return nil, errors.New("nyaa: no such host")
	}
	return f.results, nil
}

func flakySites(d *Downloader, st *store.Store, results ...indexer.Torrent) flakyIndexer {
	idx := flakyIndexer{down: &atomic.Bool{}, searches: &atomic.Int32{}, results: results}
	idx.down.Store(true)
	d.prefetch.finder = NewFinder(st, idx, discard())
	return idx
}

func quickOutage(t *testing.T) {
	t.Helper()
	recheck, retry, most := engineRecheck, searchRetry, searchRetries
	engineRecheck, searchRetry, searchRetries = 30*time.Millisecond, 30*time.Millisecond, 60*time.Millisecond
	t.Cleanup(func() { engineRecheck, searchRetry, searchRetries = recheck, retry, most })
}

func TestDownloadsWaitWhileTheEngineIsAway(t *testing.T) {
	quickQueue(t, 0, time.Second)
	quickOutage(t)
	d, st, engine := workerQueueWith(t, release(otherHash, "[Group] Show - 02 [1080p].mkv", 500))
	engine.finished[otherHash] = true
	var away atomic.Bool
	away.Store(true)
	real := engine.handler()
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if away.Load() {
			http.Error(w, "the VPN is not connected", http.StatusServiceUnavailable)
			return
		}
		real.ServeHTTP(w, r)
	}))
	t.Cleanup(srv.Close)
	d.prefetch.torrent = torrent.NewClient(srv.URL)
	ctx := context.Background()
	if _, err := st.Enqueue(ctx, 1, 1, []int{2, 3}); err != nil {
		t.Fatal(err)
	}

	until := time.Now().Add(400 * time.Millisecond)
	runUntil(t, d, func() bool { return time.Now().After(until) })
	items := queued(t, st)
	if len(items) != 2 || items[0].Episode != 2 {
		t.Fatalf("line = %+v, want both episodes in their places", items)
	}
	for _, q := range items {
		if q.State == "failed" || q.Attempts != 0 {
			t.Errorf("episode %d is %s after %d tries while the engine was away", q.Episode, q.State, q.Attempts)
		}
	}

	away.Store(false)
	eventually(t, "the waiting episode to download", func() bool {
		items := queued(t, st)
		return len(items) == 0 || items[0].Episode != 2
	})
}

func TestDownloadsWaitWhileNoSiteAnswers(t *testing.T) {
	quickQueue(t, 0, time.Second)
	quickOutage(t)
	d, st, engine := workerQueueWith(t)
	engine.finished[otherHash] = true
	sites := flakySites(d, st, release(otherHash, "[Group] Show - 02 [1080p].mkv", 500))
	ctx := context.Background()
	if _, err := st.Enqueue(ctx, 1, 1, []int{2}); err != nil {
		t.Fatal(err)
	}

	runUntil(t, d, func() bool { return sites.searches.Load() > 4 })
	if items := queued(t, st); len(items) != 1 || items[0].State == "failed" || items[0].Attempts != 0 {
		t.Fatalf("line = %+v, want the episode waiting for the sites", items)
	}
	sites.down.Store(false)
	eventually(t, "the episode to download once the sites answer", func() bool { return len(queued(t, st)) == 0 })
}

func TestTheWaitForTheSitesGrows(t *testing.T) {
	d, _ := pausableQueue(t)
	if got := d.searchWait(); got != searchRetry {
		t.Errorf("first wait = %s, want %s", got, searchRetry)
	}
	d.unsearched = time.Now().Add(-10 * time.Minute)
	if got := d.searchWait().Round(time.Minute); got != 10*time.Minute {
		t.Errorf("after ten minutes the wait = %s", got)
	}
	d.unsearched = time.Now().Add(-5 * time.Hour)
	if got := d.searchWait(); got != searchRetries {
		t.Errorf("after hours the wait = %s, want %s", got, searchRetries)
	}
}

func TestAStalledDownloadIsNotGivenUpWhileOffline(t *testing.T) {
	quickQueue(t, 0, 60*time.Millisecond)
	quickOutage(t)
	d, st, engine := workerQueueWith(t)
	engine.stuck[otherHash] = true
	engine.ids[42] = otherHash
	sites := flakySites(d, st)
	ctx := context.Background()
	if err := st.RecordTorrent(ctx, store.TorrentRecord{InfoHash: otherHash, EngineID: 42, Name: "[Group] Show - 02 [1080p].mkv",
		AnimeID: 1, EpKey: "2", FilePath: "Show - 02.mkv", TotalSize: 1 << 30}); err != nil {
		t.Fatal(err)
	}
	if _, err := st.Enqueue(ctx, 1, 1, []int{2}); err != nil {
		t.Fatal(err)
	}
	runUntil(t, d, func() bool {
		items := queued(t, st)
		return len(items) == 1 && (items[0].State == "failed" || items[0].RetryAt > 0)
	})
	if items := queued(t, st); items[0].State == "failed" {
		t.Fatalf("line = %+v, want the download to wait for the connection", items)
	}
	sites.down.Store(false)
	eventually(t, "the dead download to fail once the sites answer", func() bool {
		items := queued(t, st)
		return len(items) == 1 && items[0].State == "failed"
	})
}

func missingFolder(t *testing.T) string {
	t.Helper()
	if runtime.GOOS != "windows" {
		return filepath.Join(t.TempDir(), "gone", "downloads")
	}
	for letter := 'Z'; letter > 'D'; letter-- {
		if _, err := os.Stat(string(letter) + `:\`); errors.Is(err, os.ErrNotExist) {
			return string(letter) + `:\yoru\downloads`
		}
	}
	t.Skip("every drive letter is taken")
	return ""
}

func TestDownloadsWaitForTheirDrive(t *testing.T) {
	quickQueue(t, 0, time.Second)
	d, st, engine := workerQueueWith(t, release(otherHash, "[Group] Show - 02 [1080p].mkv", 500))
	engine.dead[otherHash] = true
	var away atomic.Bool
	away.Store(true)
	old := freeSpace
	freeSpace = func(string) (int64, string, error) {
		if away.Load() {
			return 0, "", errors.New("the device is not ready")
		}
		return 10 * MinFree, "Z:", nil
	}
	t.Cleanup(func() { freeSpace = old })
	d.WithRoom(missingFolder(t))
	ctx := context.Background()
	if _, err := st.Enqueue(ctx, 1, 1, []int{2}); err != nil {
		t.Fatal(err)
	}
	if d.roomy() {
		t.Fatal("a download would start with its drive away")
	}
	next, ok, err := st.NextQueued(ctx)
	if err != nil || !ok {
		t.Fatalf("claim: %v %v", ok, err)
	}
	d.work(ctx, ctx, next, func() bool { return false })
	if items := queued(t, st); len(items) != 1 || items[0].State != "pending" || items[0].Attempts != 0 {
		t.Fatalf("line = %+v, want the episode to wait for the drive", items)
	}
	away.Store(false)
	if !d.roomy() {
		t.Error("the drive is back, yet the queue still waits")
	}

	d.WithRoom(filepath.Join(t.TempDir(), "not made yet"))
	away.Store(true)
	if !d.roomy() {
		t.Error("a folder that is only missing stopped the queue")
	}
}

func TestAnEpisodeThatJustAiredWaitsForItsRelease(t *testing.T) {
	quickQueue(t, 0, time.Second)
	d, st, _ := workerQueueWith(t)
	ctx := context.Background()
	airs := func(at time.Time) {
		t.Helper()
		episodes, next, when := 12, 6, int(at.Unix())
		if _, err := st.ImportList(ctx, []store.Anime{{ID: 1, Romaji: "Show", Synonyms: "[]", Genres: "[]", Episodes: &episodes,
			NextEpisode: &next, NextAiringAt: &when}}, nil, store.ImportMerge); err != nil {
			t.Fatal(err)
		}
	}
	airs(time.Now().Add(6 * 24 * time.Hour))
	if _, err := st.Enqueue(ctx, 1, 1, []int{5, 3}); err != nil {
		t.Fatal(err)
	}
	runUntil(t, d, func() bool {
		items := queued(t, st)
		return len(items) == 2 && items[0].State != "active" && items[1].State != "active" && items[0].Error != nil && items[1].Error != nil
	})
	for _, q := range queued(t, st) {
		want := "failed"
		if q.Episode == 5 {
			want = "pending"
		}
		if q.State != want || q.Attempts != 0 {
			t.Errorf("episode %d is %s after %d tries, want %s", q.Episode, q.State, q.Attempts, want)
		}
	}
}

func TestAnUnansweredSiteIsAskedAgainBeforeGivingUp(t *testing.T) {
	quickQueue(t, 2, time.Second)
	d, st, _ := workerQueueWith(t)
	silent := siteThat{name: "nyaa", fails: func(string) error { return errors.New("HTTP 503") }}
	idx := indexer.Multi{Sources: []indexer.Source{silent, siteThat{name: "tokyotosho"}}}
	d.prefetch.finder = NewFinder(st, idx, discard())
	ctx := context.Background()
	if _, err := st.Enqueue(ctx, 1, 1, []int{2}); err != nil {
		t.Fatal(err)
	}
	next, _, err := st.NextQueued(ctx)
	if err != nil {
		t.Fatal(err)
	}
	d.work(ctx, ctx, next, func() bool { return false })
	if items := queued(t, st); len(items) != 1 || items[0].State != "pending" || items[0].Attempts != 1 {
		t.Fatalf("line = %+v, want another try later while a site is silent", items)
	}
	next.Attempts = queueRetries
	if _, _, err := st.ClaimQueued(ctx, 1, "2"); err != nil {
		t.Fatal(err)
	}
	d.work(ctx, ctx, next, func() bool { return false })
	if items := queued(t, st); len(items) != 1 || items[0].State != "failed" {
		t.Fatalf("line = %+v, want it to give up after its tries", items)
	}
}

func TestDownloadNowStartsWhileSomeoneWatches(t *testing.T) {
	quickQueue(t, 0, time.Second)
	d, st := workerQueue(t)
	ctx := context.Background()
	if _, err := st.Enqueue(ctx, 1, 1, []int{5, 1}); err != nil {
		t.Fatal(err)
	}
	d.Hold("9-1")
	if moved, err := d.Now(ctx, 1, "1"); err != nil || !moved {
		t.Fatalf("moved=%v err=%v", moved, err)
	}
	runUntil(t, d, func() bool { return len(queued(t, st)) == 1 })
	time.Sleep(100 * time.Millisecond)
	if items := queued(t, st); len(items) != 1 || items[0].Episode != 5 || items[0].State != "pending" {
		t.Errorf("line = %+v, want only the asked episode downloaded while watching", items)
	}
}

func TestChangingAReleaseKeepsThePauseAndTheHold(t *testing.T) {
	quickQueue(t, 0, time.Second)
	d, st := workerQueue(t)
	ctx := context.Background()
	if _, err := st.Enqueue(ctx, 1, 1, []int{1}); err != nil {
		t.Fatal(err)
	}
	if err := d.SetPaused(ctx, true); err != nil {
		t.Fatal(err)
	}
	if moved, err := d.Restart(ctx, 1, "1"); err != nil || !moved {
		t.Fatalf("moved=%v err=%v", moved, err)
	}
	if !d.Paused() {
		t.Fatal("choosing another release resumed every download")
	}
	d.Hold("9-1")
	if err := d.SetPaused(ctx, false); err != nil {
		t.Fatal(err)
	}
	until := time.Now().Add(200 * time.Millisecond)
	runUntil(t, d, func() bool { return time.Now().After(until) })
	if items := queued(t, st); len(items) != 1 || items[0].State != "pending" {
		t.Fatalf("line = %+v, want the episode to wait for the viewer", items)
	}
	d.Release("9-1")
	eventually(t, "the changed release to download", func() bool { return len(queued(t, st)) == 0 })
}

func TestPauseAllStopsWhatDownloadsOutsideTheLine(t *testing.T) {
	d, st, engine := workerQueueWith(t)
	ctx := context.Background()
	engine.ids[50], engine.ids[51], engine.ids[52] = otherHash, deadHash, packHash
	engine.paused[52] = true
	for hash, ep := range map[string]string{otherHash: "2", deadHash: "3", packHash: "4"} {
		if err := st.RecordTorrent(ctx, store.TorrentRecord{InfoHash: hash, Name: hash, AnimeID: 1, EpKey: ep, FilePath: ep + ".mkv", TotalSize: 100}); err != nil {
			t.Fatal(err)
		}
	}
	if err := st.PinCache(ctx, deadHash, 0, true); err != nil {
		t.Fatal(err)
	}

	if err := d.SetPaused(ctx, true); err != nil {
		t.Fatal(err)
	}
	if !engine.isPaused(50) {
		t.Error("a download outside the line went on after Pause all")
	}
	if engine.isPaused(51) {
		t.Error("the episode playing was paused")
	}
	if err := d.SetPaused(ctx, false); err != nil {
		t.Fatal(err)
	}
	if engine.isPaused(50) {
		t.Error("resuming left the download outside the line paused")
	}
	if !engine.isPaused(52) {
		t.Error("resuming started a download that was paused before")
	}
}

func TestLeavingAnEpisodeRespectsPauseAll(t *testing.T) {
	engine := newFakeEngine()
	p := withPack(t, engine)
	ctx := context.Background()
	p.WithPrefetcher(NewPrefetcher(p.store, p.finder, p.torrent, discard()))
	d := NewDownloader(p.store, p.prefetch, nil, discard())
	p.WithQueue(d)
	if err := d.SetPaused(ctx, true); err != nil {
		t.Fatal(err)
	}
	engine.paused[60] = false
	p.Suspend(ctx, 2, 1)
	if !engine.isPaused(60) {
		t.Error("the episode left behind downloads on while everything is paused")
	}
	if err := d.SetPaused(ctx, false); err != nil {
		t.Fatal(err)
	}
	if engine.isPaused(60) {
		t.Error("it stays paused after resuming")
	}
}

func TestLeavingOneEpisodeKeepsThePackAFriendWatches(t *testing.T) {
	engine := newFakeEngine()
	p := withPack(t, engine)
	ctx := context.Background()
	p.WithPrefetcher(NewPrefetcher(p.store, p.finder, p.torrent, discard()))
	if err := p.store.SetSetting(ctx, "cache.prefetch_full", "false"); err != nil {
		t.Fatal(err)
	}
	for i, ep := range []string{"1", "2"} {
		if err := p.store.PinPlaying(ctx, 2, ep, packHash, i); err != nil {
			t.Fatal(err)
		}
	}
	p.Suspend(ctx, 2, 1)
	if engine.isPaused(60) {
		t.Fatal("the pack was paused while a friend still watches its other episode")
	}
	if got := pinnedFiles(t, p.store); len(got) != 1 {
		t.Errorf("pinned = %v, want only the friend's episode", got)
	}
	p.Suspend(ctx, 2, 2)
	if !engine.isPaused(60) {
		t.Error("the pack downloads on with nobody watching")
	}
}

func TestDownloadAheadCarriesOnAHalfDoneEpisode(t *testing.T) {
	engine := newFakeEngine()
	p := newPlayback(t, engine, nil)
	ctx := context.Background()
	pre := NewPrefetcher(p.store, p.finder, p.torrent, discard())
	if err := p.store.SetSetting(ctx, "cache.prefetch_next", "true"); err != nil {
		t.Fatal(err)
	}
	engine.ids[7], engine.paused[7] = goodHash, true
	if err := p.store.RecordTorrent(ctx, store.TorrentRecord{InfoHash: goodHash, EngineID: 7, Name: "[Best] Sousou no Frieren - 02 [1080p].mkv",
		AnimeID: 1, EpKey: "2", FilePath: "Sousou no Frieren - 02.mkv", TotalSize: 1 << 30}); err != nil {
		t.Fatal(err)
	}

	pre.SetUserPaused(goodHash, true)
	if _, running := pre.carryOn(ctx, 1, 2); running || !engine.isPaused(7) {
		t.Fatal("a download paused by hand was resumed")
	}
	pre.SetUserPaused(goodHash, false)
	pre.linePaused = func() bool { return true }
	pre.Next(1, 1, 1, score.DefaultPreferences())
	time.Sleep(100 * time.Millisecond)
	if !engine.isPaused(7) {
		t.Fatal("an episode was loaded ahead while everything is paused")
	}
	pre.linePaused = nil
	pre.Next(1, 1, 1, score.DefaultPreferences())
	eventually(t, "the half-done next episode to carry on", func() bool { return !engine.isPaused(7) })
	engine.mu.Lock()
	engine.finished[goodHash] = true
	engine.mu.Unlock()
}

func TestLoadingAStartAsksForLittleRoom(t *testing.T) {
	ctx := context.Background()
	for _, ahead := range []string{"false", "true"} {
		engine := newFakeEngine()
		p := newPlayback(t, engine, []indexer.Torrent{release(goodHash, "[Best] Sousou no Frieren - 02 [1080p].mkv", 500)})
		p.WithPrefetcher(NewPrefetcher(p.store, p.finder, p.torrent, discard()))
		var asked atomic.Int64
		p.prefetch.WithRoom(func(_ context.Context, need int64, _ int) bool { asked.Store(need); return true })
		p.store.SetSetting(ctx, "cache.budget_bytes", "1024")
		p.store.SetSetting(ctx, "cache.prefetch_next", ahead)
		if _, err := p.ReadyNext(ctx, 1, 1); err != nil {
			t.Fatal(err)
		}
		want := int64(readiedRoom)
		if ahead == "true" {
			want = 1 << 30
		}
		if asked.Load() != want {
			t.Errorf("with Download ahead %s it asked for %d bytes, want %d", ahead, asked.Load(), want)
		}
	}
}

func TestAPausedLineStaysQuietAfterARestart(t *testing.T) {
	d, st, engine := workerQueueWith(t)
	ctx := context.Background()
	engine.ids[50] = otherHash
	if err := st.RecordTorrent(ctx, store.TorrentRecord{InfoHash: otherHash, Name: "Show - 02", AnimeID: 1, EpKey: "2", FilePath: "2.mkv", TotalSize: 100}); err != nil {
		t.Fatal(err)
	}
	if err := st.SetHandResumed(ctx, otherHash, true); err != nil {
		t.Fatal(err)
	}
	if err := st.SetSetting(ctx, pausedSetting, "true"); err != nil {
		t.Fatal(err)
	}
	d.Quiet(ctx)
	if !engine.isPaused(50) {
		t.Fatal("a download went on after a restart though everything is paused")
	}
	if err := d.SetPaused(ctx, false); err != nil {
		t.Fatal(err)
	}
	if engine.isPaused(50) {
		t.Error("resuming left it paused")
	}
}
