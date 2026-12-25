package library

import (
	"context"
	"errors"
	"slices"
	"testing"

	"yoru/internal/score"
	"yoru/internal/store"
)

func replacedFirstEpisode(t *testing.T, picked bool) (*Playback, *fakeEngine) {
	t.Helper()
	engine := newFakeEngine()
	p := newPlayback(t, engine, nil)
	ctx := context.Background()
	engine.ids[1], engine.ids[2] = goodHash, otherHash
	for _, r := range []store.TorrentRecord{
		{InfoHash: goodHash, EngineID: 1, Name: "[Old] Sousou no Frieren - 01 [1080p].mkv"},
		{InfoHash: otherHash, EngineID: 2, Name: "[Picked] Sousou no Frieren - 01 [1080p].mkv", Manual: picked, Picked: picked},
	} {
		r.AnimeID, r.EpKey, r.FilePath, r.TotalSize = 1, "1", r.Name, 1<<30
		if err := p.store.RecordTorrent(ctx, r); err != nil {
			t.Fatal(err)
		}
	}
	if err := p.store.SetCacheBytes(ctx, goodHash, 0, 1<<30, true); err != nil {
		t.Fatal(err)
	}
	if err := p.store.SetCacheBytes(ctx, otherHash, 0, 1<<20, false); err != nil {
		t.Fatal(err)
	}
	return p, engine
}

func reopenFirst(t *testing.T, p *Playback) *Session {
	t.Helper()
	session, ok, err := p.reattach(context.Background(), PlayRequest{AnimeID: 1, Episode: 1, Season: 1, Prefs: score.DefaultPreferences()})
	if err != nil || !ok || session == nil {
		t.Fatalf("reattach = %v, %v, %v", session, ok, err)
	}
	return session
}

func TestReopeningAnEpisodePlaysTheReleasePickedByHand(t *testing.T) {
	p, _ := replacedFirstEpisode(t, true)
	if session := reopenFirst(t, p); session.InfoHash != otherHash {
		t.Errorf("playing %s, want the release picked by hand, not the finished copy it replaced", session.InfoHash)
	}
	ctx := context.Background()
	if got, ok, _ := p.store.TorrentForEpisode(ctx, 1, "1"); !ok || got.InfoHash != otherHash {
		t.Fatalf("episode 1 holds %s, want the pick", got.InfoHash)
	}
	if old, err := p.store.Superseded(ctx, 1, "1"); err != nil || slices.Contains(old, otherHash) {
		t.Fatalf("superseded %v (%v): the clean-up would delete the pick", old, err)
	}
}

func TestPlayingTheOldCopyKeepsABetterOneThatFailed(t *testing.T) {
	p, engine := replacedFirstEpisode(t, true)
	ctx := context.Background()
	if err := p.store.EnqueueRelease(ctx, 1, 1, 1, otherHash, "[Picked] Sousou no Frieren - 01 [1080p].mkv"); err != nil {
		t.Fatal(err)
	}
	if _, ok, err := p.store.ClaimQueued(ctx, 1, "1"); err != nil || !ok {
		t.Fatalf("claim: %v %v", ok, err)
	}
	if err := p.store.FinishQueued(ctx, 1, "1", otherHash, errors.New("no peers")); err != nil {
		t.Fatal(err)
	}
	if session := reopenFirst(t, p); session.InfoHash != goodHash {
		t.Fatalf("playing %s, want the finished copy once the better one failed", session.InfoHash)
	}
	dropSuperseded(ctx, p.store, nil, p.log, 1, "1", nil)
	if engine.ids[2] != otherHash {
		t.Error("the unfinished better copy left the engine")
	}
	if got, ok, _ := p.store.TorrentForEpisode(ctx, 1, "1"); !ok || got.InfoHash != otherHash {
		t.Errorf("episode 1 holds %s, want the unfinished better copy kept for another try", got.InfoHash)
	}
	if old, err := p.store.Superseded(ctx, 1, "1"); err != nil || slices.Contains(old, otherHash) {
		t.Errorf("superseded %v (%v): the clean-up would delete what the better copy has so far", old, err)
	}
}

func TestAnAutomaticReplacementStillLetsTheFinishedCopyPlay(t *testing.T) {
	p, _ := replacedFirstEpisode(t, false)
	if session := reopenFirst(t, p); session.InfoHash != goodHash {
		t.Errorf("playing %s, want the finished copy while the automatic replacement downloads", session.InfoHash)
	}
}

func TestAPickThatCannotPlayFallsBackToTheFinishedCopy(t *testing.T) {
	p, engine := replacedFirstEpisode(t, true)
	delete(engine.ids, 2)
	if session := reopenFirst(t, p); session.InfoHash != goodHash {
		t.Errorf("playing %s, want the finished copy when the pick is gone from the engine", session.InfoHash)
	}
	if wasAdded(engine, otherHash) {
		t.Error("the lost pick was fetched again instead of playing the finished copy")
	}
}
