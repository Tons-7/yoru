package library

import (
	"context"
	"errors"
	"slices"
	"strings"
	"testing"
	"time"

	"yoru/internal/indexer"
	"yoru/internal/store"
)

func TestReadyNextGetsTheNextEpisodesStartThenWaits(t *testing.T) {
	ctx := context.Background()

	withPrefetch := func(p *Playback) *Playback {
		return p.WithPrefetcher(NewPrefetcher(p.store, p.finder, p.torrent, discard()))
	}
	heldPaused := func(t *testing.T) (*Playback, *fakeEngine) {
		t.Helper()
		engine := newFakeEngine()
		p := withPrefetch(newPlayback(t, engine, nil))
		engine.ids[7] = goodHash
		engine.paused[7] = true
		if err := p.store.RecordTorrent(ctx, store.TorrentRecord{
			InfoHash: goodHash, EngineID: 7, Name: "[Best] Sousou no Frieren - 02 [1080p].mkv",
			AnimeID: 1, EpKey: "2", FilePath: "Sousou no Frieren - 02.mkv", TotalSize: 1 << 30,
		}); err != nil {
			t.Fatal(err)
		}
		return p, engine
	}

	p, engine := heldPaused(t)
	next, err := p.ReadyNext(ctx, 1, 1)
	if err != nil || next != (store.Pick{AnimeID: 1, Episode: 2}) {
		t.Fatalf("ready next = %+v, %v; want episode 2", next, err)
	}
	if !engine.isPaused(7) {
		t.Error("with Download ahead off, episode 2 kept downloading after its start was loaded")
	}

	p, engine = heldPaused(t)
	engine.dead[goodHash] = true
	if _, err := p.ReadyNext(ctx, 1, 1); err == nil {
		t.Error("its start could not be read, yet readying reported it loaded")
	}
	if !engine.isPaused(7) {
		t.Error("with Download ahead off, episode 2 kept downloading after its start failed to load")
	}

	p, engine = heldPaused(t)
	if err := p.store.SetSetting(ctx, "cache.prefetch_next", "true"); err != nil {
		t.Fatal(err)
	}
	if _, err := p.ReadyNext(ctx, 1, 1); err != nil {
		t.Fatal(err)
	}
	if engine.isPaused(7) {
		t.Error("with Download ahead on, the readied episode 2 was paused")
	}

	p, engine = heldPaused(t)
	engine.paused[7] = false
	if _, err := p.ReadyNext(ctx, 1, 1); err != nil {
		t.Fatal(err)
	}
	if engine.isPaused(7) {
		t.Error("episode 2 was already downloading, and readying paused it")
	}

	p, engine = heldPaused(t)
	engine.included[7] = []bool{true, true}
	if _, err := p.ReadyNext(ctx, 1, 1); err != nil {
		t.Fatal(err)
	}
	if !engine.isPaused(7) {
		t.Error("a pack waiting its turn was left running after readying")
	}
	if slices.Contains(engine.filed, "7/0 exclude") {
		t.Error("readying dropped an episode the queue still wants from its pack")
	}

	p, engine = heldPaused(t)
	p.EnterStage(1, 2, Stage{Step: "search"})
	if _, err := p.ReadyNext(ctx, 1, 1); err != nil {
		t.Fatal(err)
	}
	p.ClearStage(1, 2)
	if engine.isPaused(7) {
		t.Error("episode 2 was started while it was readied, and readying paused it")
	}

	p, engine = heldPaused(t)
	if err := p.store.SetCacheBytes(ctx, goodHash, 0, 10, false); err != nil {
		t.Fatal(err)
	}
	if err := p.store.PinCache(ctx, goodHash, 0, true); err != nil {
		t.Fatal(err)
	}
	if _, err := p.ReadyNext(ctx, 1, 1); err != nil {
		t.Fatal(err)
	}
	if engine.isPaused(7) || slices.Contains(engine.filed, "7/0 exclude") {
		t.Errorf("episode 2 plays, and readying rested it: paused %v, files %v", engine.isPaused(7), engine.filed)
	}

	engine = newFakeEngine()
	p = withPrefetch(newPlayback(t, engine, []indexer.Torrent{release(otherHash, "[Best] Sousou no Frieren - 02 [1080p].mkv", 80)}))
	if err := p.store.SetSetting(ctx, "playback.ready_next", "false"); err != nil {
		t.Fatal(err)
	}
	if _, err := p.ReadyNext(ctx, 1, 1); !errors.Is(err, errNotReadied) || len(engine.added) != 0 {
		t.Fatalf("with Load its start off: err %v, added %v; want nothing fetched", err, engine.added)
	}
	if err := p.store.SetSetting(ctx, "playback.ready_next", "true"); err != nil {
		t.Fatal(err)
	}
	if _, err := p.ReadyNext(ctx, 1, 1); err != nil {
		t.Fatalf("with Load its start on: %v", err)
	}
	if !slices.Contains(engine.added, otherHash) {
		t.Fatalf("episode 2 wasn't fetched: added %v", engine.added)
	}
	rec, _, _ := p.store.TorrentForEpisode(ctx, 1, "2")
	if !engine.isPaused(rec.EngineID) {
		t.Error("a release found and started only to load its start was left downloading")
	}
}

func TestAnEpisodeReadiedAheadGoesIfItIsNotPlayed(t *testing.T) {
	ctx := context.Background()
	readied := func(t *testing.T) (*Playback, *fakeEngine) {
		t.Helper()
		engine := newFakeEngine()
		p := newPlayback(t, engine, []indexer.Torrent{release(otherHash, "[Best] Sousou no Frieren - 02 [1080p].mkv", 80)})
		p = p.WithPrefetcher(NewPrefetcher(p.store, p.finder, p.torrent, discard()))
		if _, err := p.ReadyNext(ctx, 1, 1); err != nil {
			t.Fatal(err)
		}
		return p, engine
	}
	marked := func(t *testing.T, p *Playback) []store.ReadiedTorrent {
		t.Helper()
		list, err := p.store.ReadiedTorrents(ctx)
		if err != nil {
			t.Fatal(err)
		}
		return list
	}
	age := func(t *testing.T, p *Playback) {
		t.Helper()
		if err := p.store.MarkReadied(ctx, otherHash, time.Now().Add(-2*time.Hour).Unix()); err != nil {
			t.Fatal(err)
		}
	}

	p, engine := readied(t)
	if list := marked(t, p); len(list) != 1 || !strings.EqualFold(list[0].InfoHash, otherHash) {
		t.Fatalf("the download readying added was not marked: %+v", list)
	}
	rows, err := p.store.DownloadStatus(ctx)
	if err != nil || len(rows) != 1 {
		t.Fatalf("downloads = %+v, %v", rows, err)
	}
	if until := time.UnixMilli(rows[0].Readied); until.Before(time.Now().Add(50*time.Minute)) || until.After(time.Now().Add(61*time.Minute)) {
		t.Errorf("Downloads says it goes at %v; want about an hour from now", until)
	}
	if n, err := p.TidyReadied(ctx); err != nil || n != 0 || len(engine.deleted) != 0 {
		t.Fatalf("removed %d (%v), deleted %v within the hour; want it kept", n, err, engine.deleted)
	}
	age(t, p)
	if n, err := p.TidyReadied(ctx); err != nil || n != 1 || !slices.Contains(engine.deleted, otherHash) {
		t.Fatalf("removed %d (%v), deleted %v after the hour; want it gone", n, err, engine.deleted)
	}
	if _, held, _ := p.store.TorrentForEpisode(ctx, 1, "2"); held {
		t.Error("the removed download is still recorded for episode 2")
	}

	p, engine = readied(t)
	rec, _, _ := p.store.TorrentForEpisode(ctx, 1, "2")
	if err := p.store.PinPlaying(ctx, 1, "2", rec.InfoHash, rec.FileIndex); err != nil {
		t.Fatal(err)
	}
	if list := marked(t, p); len(list) != 0 {
		t.Errorf("episode 2 played, and its download is still marked to go: %+v", list)
	}
	age(t, p)
	if list := marked(t, p); len(list) != 1 {
		t.Fatalf("marked = %+v", list)
	}
	if n, _ := p.TidyReadied(ctx); n != 0 || len(engine.deleted) != 0 || len(marked(t, p)) != 0 {
		t.Errorf("a playing episode's download was removed or kept its mark: removed %d, deleted %v", n, engine.deleted)
	}

	p, engine = readied(t)
	age(t, p)
	rec, _, _ = p.store.TorrentForEpisode(ctx, 1, "2")
	if err := p.store.RecordTorrent(ctx, rec); err != nil {
		t.Fatal(err)
	}
	if list := marked(t, p); len(list) != 0 {
		t.Errorf("the same release added again for another reason kept its old mark: %+v", list)
	}
	if n, _ := p.TidyReadied(ctx); n != 0 || len(engine.deleted) != 0 {
		t.Errorf("a release added again was removed by the clean-up: deleted %v", engine.deleted)
	}

	p, engine = readied(t)
	age(t, p)
	if _, err := p.store.Enqueue(ctx, 1, 1, []int{2}); err != nil {
		t.Fatal(err)
	}
	if n, _ := p.TidyReadied(ctx); n != 0 || len(engine.deleted) != 0 {
		t.Errorf("episode 2 was put in the download queue, and the clean-up removed it: deleted %v", engine.deleted)
	}
	if list := marked(t, p); len(list) != 0 {
		t.Errorf("a queued episode still shows as loaded ahead: %+v", list)
	}

	p, engine = readied(t)
	age(t, p)
	if err := p.store.SetCacheBytes(ctx, otherHash, 0, 10, false); err != nil {
		t.Fatal(err)
	}
	if _, err := p.store.KeepDownload(ctx, otherHash, true); err != nil {
		t.Fatal(err)
	}
	if rows, err := p.store.DownloadStatus(ctx); err != nil || len(rows) != 1 || rows[0].Readied != 0 {
		t.Errorf("Keep left the row under Loaded ahead: %+v, %v", rows, err)
	}
	if n, _ := p.TidyReadied(ctx); n != 0 || len(engine.deleted) != 0 {
		t.Errorf("a kept download was removed: deleted %v", engine.deleted)
	}

	p, engine = readied(t)
	age(t, p)
	if _, err := p.ReadyNext(ctx, 1, 1); err != nil {
		t.Fatal(err)
	}
	list := marked(t, p)
	if len(list) != 1 || time.Since(time.Unix(list[0].At, 0)) > time.Minute {
		t.Fatalf("episode 1 was near its end again, and episode 2's hour did not start over: %+v", list)
	}
	if n, _ := p.TidyReadied(ctx); n != 0 || len(engine.deleted) != 0 {
		t.Errorf("an episode readied again just now was removed by its first hour: deleted %v", engine.deleted)
	}

	p, engine = readied(t)
	age(t, p)
	p.prefetch.SetUserPaused(otherHash, true)
	if n, _ := p.TidyReadied(ctx); n != 0 || len(engine.deleted) != 0 || len(marked(t, p)) != 0 {
		t.Errorf("a download paused by hand was removed or still shows as loaded ahead: deleted %v", engine.deleted)
	}

	p, engine = readied(t)
	age(t, p)
	stays := func(why string) {
		t.Helper()
		if n, _ := p.TidyReadied(ctx); n != 0 || len(engine.deleted) != 0 || len(marked(t, p)) != 1 {
			t.Errorf("%s: removed %d, deleted %v, marked %+v; want it kept for a later try", why, n, engine.deleted, marked(t, p))
		}
		if _, held, _ := p.store.TorrentForEpisode(ctx, 1, "2"); !held {
			t.Errorf("%s: the download is no longer recorded for episode 2", why)
		}
	}
	p.EnterStage(1, 2, Stage{Step: "search"})
	stays("episode 2 is being opened")
	p.ClearStage(1, 2)
	release := p.prefetch.claimWhile(otherHash)
	stays("another job is using the download")
	release()
	engine.mu.Lock()
	engine.refuses = true
	engine.mu.Unlock()
	stays("the engine refused to delete it")
	engine.mu.Lock()
	engine.refuses = false
	engine.mu.Unlock()
	if n, err := p.TidyReadied(ctx); err != nil || n != 1 || !slices.Contains(engine.deleted, otherHash) {
		t.Errorf("removed %d (%v), deleted %v once nothing held it back; want it gone", n, err, engine.deleted)
	}

	engine = newFakeEngine()
	p = newPlayback(t, engine, nil)
	p = p.WithPrefetcher(NewPrefetcher(p.store, p.finder, p.torrent, discard()))
	engine.ids[7] = goodHash
	engine.paused[7] = true
	if err := p.store.RecordTorrent(ctx, store.TorrentRecord{
		InfoHash: goodHash, EngineID: 7, Name: "[Best] Sousou no Frieren - 02 [1080p].mkv",
		AnimeID: 1, EpKey: "2", FilePath: "Sousou no Frieren - 02.mkv", TotalSize: 1 << 30,
	}); err != nil {
		t.Fatal(err)
	}
	if _, err := p.ReadyNext(ctx, 1, 1); err != nil {
		t.Fatal(err)
	}
	if list := marked(t, p); len(list) != 0 {
		t.Errorf("a download that was already there was marked to go: %+v", list)
	}
}
