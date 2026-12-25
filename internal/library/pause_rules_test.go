package library

import (
	"context"
	"slices"
	"testing"
	"time"

	"yoru/internal/player"
	"yoru/internal/score"
	"yoru/internal/store"
)

func recordPart(t *testing.T, st *store.Store, hash, ep string, file int) {
	t.Helper()
	if err := st.RecordTorrent(context.Background(), store.TorrentRecord{InfoHash: hash, EngineID: 50, Name: "[Pack] Show",
		AnimeID: 1, EpKey: ep, FilePath: "Show - 0" + ep + ".mkv", FileIndex: file, TotalSize: 100}); err != nil {
		t.Fatal(err)
	}
}

func TestDownloadAnywayCoversTheEpisodeReopenedInAnotherQuality(t *testing.T) {
	d, _ := pausableQueue(t)
	d.Hold("1-1")
	d.Proceed()
	d.Release("1-1")
	stopped := false
	d.track(&inFlight{animeID: 3, epKey: "1", stop: func() { stopped = true }})
	d.Hold("1-1-dev720")
	if stopped || d.held() {
		t.Error("the same episode opened in another quality stopped the queue again")
	}
	d.Hold("2-1")
	if !stopped || !d.held() {
		t.Error("another episode didn't make the queue wait")
	}
}

func TestPickingAPausedPackLeavesItsOtherEpisodesPaused(t *testing.T) {
	d, st, engine := workerQueueWith(t, release(otherHash, "[Pack] Show - 04 [1080p].mkv", 50))
	ctx := context.Background()
	recordPart(t, st, otherHash, "2", 2)
	engine.ids[50] = otherHash
	engine.finished[otherHash] = true
	d.SetUserPaused(otherHash, true)

	if err := d.prefetch.DownloadRelease(ctx, 1, 4, 1, score.DefaultPreferences(), time.Minute, otherHash); err != nil {
		t.Fatal(err)
	}
	if d.PausedByHand(otherHash) {
		t.Error("the pack still counts as paused though an episode was picked from it")
	}
	if !d.PausedByHand(FileKey(otherHash, 2)) {
		t.Error("episode 2 of the pack was started again with the picked one")
	}
	if !slices.Contains(engine.filed, "50/2 exclude") {
		t.Errorf("files touched: %v; want episode 2 left out", engine.filed)
	}
}

func TestRemovingADownloadStillLookingForDataLeavesNothingBehind(t *testing.T) {
	d, st, engine := workerQueueWith(t, release(otherHash, "[Slow] Show - 02 [1080p].mkv", 50))
	engine.stuck[otherHash] = true
	ctx := t.Context()
	if _, err := st.Enqueue(ctx, 1, 1, []int{2}); err != nil {
		t.Fatal(err)
	}
	cancelled := false
	runUntil(t, d, func() bool {
		if _, going := d.prefetch.peekFetching(1, 2); going && !cancelled {
			cancelled = true
			if _, err := d.Cancel(ctx, 1, "2"); err != nil {
				t.Error(err)
			}
		}
		return cancelled && engine.wasDeleted(otherHash)
	})
	if rec, ok, _ := st.TorrentForEpisode(ctx, 1, "2"); ok {
		t.Errorf("the removed episode is on record again: %+v", rec)
	}
}

func TestAFailedFetchPutsAPackAlreadyInTheEngineBack(t *testing.T) {
	d, _, engine := workerQueueWith(t)
	ctx := context.Background()
	engine.ids[50] = otherHash
	engine.paused[50] = true
	engine.included[50] = []bool{true, false}

	back := d.prefetch.asItWas(ctx, otherHash, 1)
	if back == nil {
		t.Fatal("a pack already in the engine counts as one this fetch added; it would be deleted")
	}
	engine.mu.Lock()
	engine.paused[50] = false
	engine.mu.Unlock()
	back(ctx)
	if !engine.isPaused(50) {
		t.Error("the pack was paused before and runs now")
	}
	if !slices.Contains(engine.filed, "50/1 exclude") {
		t.Errorf("files touched: %v; want the tried episode left out again", engine.filed)
	}
	if d.prefetch.asItWas(ctx, thirdHash, 0) != nil {
		t.Error("a release that was not in the engine should be discarded, not put back")
	}
}

func TestASlowPackIsKeptForAnEpisodeAlreadyThere(t *testing.T) {
	d, st, engine := workerQueueWith(t)
	ctx := context.Background()
	engine.ids[50] = otherHash
	d.prefetch.ruleOut(1, 2, otherHash)
	rec := store.TorrentRecord{InfoHash: otherHash, FileIndex: 1, TotalSize: 100, AnimeID: 1, EpKey: "3"}
	progress := func(have int64) {
		engine.mu.Lock()
		engine.progress = map[int][]int64{50: {0, have}}
		engine.mu.Unlock()
	}

	progress(60)
	if d.prefetch.passOver(ctx, rec) {
		t.Error("an episode 60% downloaded would start again from another release")
	}
	progress(10)
	if !d.prefetch.passOver(ctx, rec) {
		t.Error("a slow release with little downloaded should be passed over")
	}
	rec.Manual = true
	if d.prefetch.passOver(ctx, rec) {
		t.Error("a release picked by hand was passed over")
	}
	rec.Manual = false
	recordPart(t, st, otherHash, "3", 1)
	if err := st.SetCacheBytes(ctx, otherHash, 1, 100, true); err != nil {
		t.Fatal(err)
	}
	if d.prefetch.passOver(ctx, rec) {
		t.Error("a finished episode would download again")
	}
}

func TestAPausedEpisodeThatFinishedLeavesTheLine(t *testing.T) {
	_, st, _ := workerQueueWith(t)
	ctx := context.Background()
	if _, err := st.Enqueue(ctx, 1, 1, []int{1, 2}); err != nil {
		t.Fatal(err)
	}
	for _, ep := range []string{"1", "2"} {
		if _, err := st.SetQueuedPaused(ctx, 1, ep, true); err != nil {
			t.Fatal(err)
		}
	}
	if n, err := st.DropFinishedPaused(ctx); err != nil || n != 1 {
		t.Fatalf("dropped %d, err %v; want only the finished episode", n, err)
	}
	if left := queued(t, st); len(left) != 1 || left[0].EpKey != "2" {
		t.Errorf("left in line: %+v, want episode 2", left)
	}

	if _, err := st.Enqueue(ctx, 1, 1, []int{1}); err != nil {
		t.Fatal(err)
	}
	if _, err := st.SetQueuedRelease(ctx, 1, "1", otherHash, "[Other] Show - 01"); err != nil {
		t.Fatal(err)
	}
	if _, err := st.SetQueuedPaused(ctx, 1, "1", true); err != nil {
		t.Fatal(err)
	}
	if n, err := st.DropFinishedPaused(ctx); err != nil || n != 0 {
		t.Errorf("dropped %d, err %v; another release was chosen and is still to come", n, err)
	}
}

func TestADesktopPlayerMakesTheQueueWait(t *testing.T) {
	d, st, engine := workerQueueWith(t)
	ctx := context.Background()
	recordPart(t, st, otherHash, "2", 0)
	engine.ids[50] = otherHash
	d.WhenArrived(func(context.Context, string) bool { return true })

	mpv := &fakePlayer{events: make(chan player.Event, 1)}
	p := NewPlayback(st, nil, d.prefetch.torrent, mpv, t.TempDir(), discard()).WithQueue(d)
	d.WhenArrived(func(ctx context.Context, id string) bool { return !p.OutsideArriving(ctx, id) })
	session := &Session{InfoHash: otherHash, FileIndex: 0, StreamURL: "http://127.0.0.1:1/x"}
	req := PlayRequest{AnimeID: 1, Episode: 2, External: true}

	if err := p.launch(ctx, req, session); err != nil {
		t.Fatal(err)
	}
	if !d.held() || !d.Watching() {
		t.Fatal("the queue keeps downloading beside an episode still arriving in mpv")
	}
	d.releaseArrived(ctx)
	if !d.held() {
		t.Error("the hold was dropped though the episode is still arriving")
	}
	mpv.events <- player.Event{Kind: player.EventExit}
	for end := time.Now().Add(5 * time.Second); d.held() && time.Now().Before(end); {
		time.Sleep(10 * time.Millisecond)
	}
	if d.held() {
		t.Error("the queue still waits after mpv closed")
	}

	if err := st.SetCacheBytes(ctx, otherHash, 0, 100, true); err != nil {
		t.Fatal(err)
	}
	if err := p.launch(ctx, req, session); err != nil {
		t.Fatal(err)
	}
	if d.held() {
		t.Error("an episode already downloaded makes the queue wait")
	}
	close(mpv.events)
}
