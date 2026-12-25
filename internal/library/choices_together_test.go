package library

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"testing"

	"yoru/internal/indexer"
	"yoru/internal/score"
	"yoru/internal/store"
)

type silentIndexer struct{}

func (silentIndexer) Name() string { return "silent" }
func (silentIndexer) Search(context.Context, indexer.Query) ([]indexer.Torrent, error) {
	return nil, errors.New("no answer")
}

func TestBackToAutomaticIsNotHeldByThePickItForgot(t *testing.T) {
	ctx := context.Background()
	engine := newFakeEngine()
	engine.next = 10
	best := release(goodHash, "[Best] Sousou no Frieren - 01 [1080p].mkv", 90)
	pick := release(otherHash, "[Picked] Sousou no Frieren - 01 [1080p].mkv", 90)
	p := withFetcher(newPlayback(t, engine, []indexer.Torrent{best, pick}))
	engine.ids[2] = otherHash
	if err := p.store.RecordTorrent(ctx, store.TorrentRecord{InfoHash: otherHash, EngineID: 2, Name: pick.Title, AnimeID: 1,
		EpKey: "1", FilePath: pick.Title, TotalSize: 1 << 30, Manual: true, Picked: true}); err != nil {
		t.Fatal(err)
	}
	ask := askFor(1)
	ask.Prefs.PreferGroups = []string{"Best"}
	if s, err := p.Start(ctx, ask); err != nil || s.InfoHash != otherHash {
		t.Fatalf("playing %+v (%v), want the pick", s, err)
	}
	if err := p.Automatic(ctx, 1, 1); err != nil {
		t.Fatal(err)
	}
	if s, err := p.Start(ctx, ask); err != nil || s.InfoHash != goodHash {
		t.Errorf("playing %+v (%v), want the preferred group again", s, err)
	}
}

func finishedAndBetter(t *testing.T) (*Playback, *fakeEngine) {
	t.Helper()
	ctx := context.Background()
	engine := newFakeEngine()
	engine.finished[goodHash] = true
	p := withFetcher(newPlayback(t, engine, nil))
	holding(t, p, engine, 7, goodHash, "[Old] Sousou no Frieren - 01 [720p].mkv", "1")
	if err := p.store.SetCacheBytes(ctx, goodHash, 0, 1<<30, true); err != nil {
		t.Fatal(err)
	}
	engine.ids[8] = otherHash
	name := "[New] Sousou no Frieren - 01 [1080p].mkv"
	if err := p.store.RecordTorrent(ctx, store.TorrentRecord{InfoHash: otherHash, EngineID: 8, Name: name, AnimeID: 1,
		EpKey: "1", FilePath: name, TotalSize: 1 << 30, Manual: true, Picked: true}); err != nil {
		t.Fatal(err)
	}
	if err := p.store.SetCacheBytes(ctx, otherHash, 0, 1<<20, false); err != nil {
		t.Fatal(err)
	}
	return p, engine
}

func TestPlayingTheOldCopyLeavesThePausedBetterOnePaused(t *testing.T) {
	ctx := context.Background()
	p, _ := finishedAndBetter(t)
	if err := p.store.EnqueueRelease(ctx, 1, 1, 1, otherHash, "new"); err != nil {
		t.Fatal(err)
	}
	if ok, err := p.store.SetQueuedPaused(ctx, 1, "1", true); err != nil || !ok {
		t.Fatalf("pause: %v %v", ok, err)
	}
	for range 2 {
		if s := startFirst(t, p); s.InfoHash != goodHash {
			t.Fatalf("playing %s, want the finished copy", s.InfoHash)
		}
		if rows, err := p.store.QueuedDownloads(ctx); err != nil || len(rows) != 1 || rows[0].State != "paused" {
			t.Fatalf("line %+v (%v), want the better copy still paused", rows, err)
		}
	}
}

func TestASharperDownloadLeavesThePickAlone(t *testing.T) {
	ctx := context.Background()
	p, engine := finishedAndBetter(t)
	own := filepath.Join(t.TempDir(), "Frieren - 01.mkv")
	if err := os.WriteFile(own, make([]byte, 1024), 0o644); err != nil {
		t.Fatal(err)
	}
	if _, err := p.store.SaveLocalFiles(ctx, 77, []store.LocalFile{
		{Path: own, Size: 1024, AnimeID: 1, Episode: 1, Season: 1, Resolution: "480p", Confidence: 1},
	}); err != nil {
		t.Fatal(err)
	}
	if s := startFirst(t, p); s.InfoHash != goodHash {
		t.Fatalf("playing %+v, want the finished download", s)
	}
	if rec, _, _ := p.store.TorrentForEpisode(ctx, 1, "1"); rec.InfoHash != otherHash {
		t.Errorf("the episode belongs to %s now, want the pick that is still loading", rec.InfoHash)
	}
	p.LetGo(ctx, 1, 1)
	if engine.wasDeleted(otherHash) {
		t.Error("the pick was deleted while it was loading")
	}
}

func TestLoadingAheadLeavesAStoppedBetterCopyAlone(t *testing.T) {
	ctx := context.Background()
	p, _ := finishedAndBetter(t)
	if err := p.store.EnqueueRelease(ctx, 1, 1, 1, otherHash, "new"); err != nil {
		t.Fatal(err)
	}
	if _, err := p.store.Dequeue(ctx, 1, "1"); err != nil {
		t.Fatal(err)
	}
	if id, started := p.prefetch.carryOn(ctx, 1, 1); started {
		t.Errorf("torrent %d was started", id)
	}
}

func TestAReadiedEpisodePlaysWhenTheSitesAreDownAfterTheRulesChanged(t *testing.T) {
	ctx := context.Background()
	engine := newFakeEngine()
	p := withFetcher(newPlayback(t, engine, []indexer.Torrent{release(goodHash, "[Best] Sousou no Frieren - 02 [1080p].mkv", 90)}))
	if _, err := p.ReadyNext(ctx, 1, 1); err != nil {
		t.Fatal(err)
	}
	p.prefetch.PrefsChanged()
	p.finder = NewFinder(p.store, silentIndexer{}, discard())

	refused := askFor(2)
	refused.Prefs.AvoidGroups = []string{"Best"}
	if s, err := p.Start(ctx, refused); err == nil {
		t.Errorf("playing %s, a group that is avoided now", s.InfoHash)
	}
	if s, err := p.Start(ctx, askFor(2)); err != nil || s.InfoHash != goodHash {
		t.Errorf("playing %+v (%v), want the readied release while no site answers", s, err)
	}
}

func TestTheLastChoicesKeepTheChosenAudio(t *testing.T) {
	ctx := context.Background()
	hi10 := release(goodHash, "[Group] Sousou no Frieren - 01 [1080p][Hi10P].mkv", 90)
	normal := release(otherHash, "[Best] Sousou no Frieren - 01 [1080p].mkv", 90)
	tried := []string{otherHash}
	p := newPlayback(t, newFakeEngine(), []indexer.Torrent{normal, hi10})
	prefs := score.DefaultPreferences()
	if _, err := p.finder.Find(ctx, Request{AnimeID: 1, Episode: 1, Season: 1, Prefs: prefs}); err != nil {
		t.Fatal(err)
	}
	key := foundKey{1, 1, 1}
	if got := p.finder.lastOnes(key, prefs, tried); len(got) != 1 {
		t.Fatalf("%d last choices, want the 10-bit one", len(got))
	}
	prefs.Audio = "dub"
	if got := p.finder.lastOnes(key, prefs, tried); len(got) != 0 {
		t.Errorf("a dub was asked for and %q is offered", got[0].Torrent.Title)
	}
}

func TestASpecialInsideAPackIsNotCalledMissing(t *testing.T) {
	st := harborStore(t)
	f := NewFinder(st, fixedIndexer{[]indexer.Torrent{sized("pack", harborPack, 90, 9)}}, discard())
	if _, err := f.Find(context.Background(), Request{AnimeID: harborSpecial, Episode: 1, Prefs: score.DefaultPreferences()}); err != nil {
		t.Fatal(err)
	}
	if f.foundNone(harborSpecial, 1) {
		t.Error("the special counts as having no release")
	}
	f = NewFinder(st, fixedIndexer{}, discard())
	if _, err := f.Find(context.Background(), Request{AnimeID: harborSpecial, Episode: 1, Prefs: score.DefaultPreferences()}); err != nil {
		t.Fatal(err)
	}
	if !f.foundNone(harborSpecial, 1) {
		t.Error("with no release at all it doesn't count as missing")
	}
}
