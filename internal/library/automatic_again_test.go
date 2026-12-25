package library

import (
	"context"
	"slices"
	"testing"
	"time"

	"yoru/internal/indexer"
	"yoru/internal/store"
)

func pickedFirst(t *testing.T, finished bool, results ...indexer.Torrent) (*Playback, *fakeEngine) {
	t.Helper()
	ctx := context.Background()
	engine := newFakeEngine()
	engine.next = 10
	p := withFetcher(newPlayback(t, engine, results))
	engine.ids[2] = otherHash
	name := "[Picked] Sousou no Frieren - 01 [720p].mkv"
	if err := p.store.RecordTorrent(ctx, store.TorrentRecord{InfoHash: otherHash, EngineID: 2, Name: name, AnimeID: 1,
		EpKey: "1", FilePath: name, TotalSize: 1 << 30, Manual: true, Picked: true}); err != nil {
		t.Fatal(err)
	}
	if err := p.store.SetCacheBytes(ctx, otherHash, 0, 1<<30, finished); err != nil {
		t.Fatal(err)
	}
	return p, engine
}

func startFirst(t *testing.T, p *Playback) *Session {
	t.Helper()
	session, err := p.Start(context.Background(), askFor(1))
	if err != nil {
		t.Fatal(err)
	}
	return session
}

func TestBackToAutomaticSearchesAgainAndForgetsThePick(t *testing.T) {
	ctx := context.Background()
	best := release(goodHash, "[Best] Sousou no Frieren - 01 [1080p].mkv", 90)
	for _, finished := range []bool{false, true} {
		p, _ := pickedFirst(t, finished, best)
		if s := startFirst(t, p); s.InfoHash != otherHash || !s.Picked {
			t.Fatalf("finished %v: playing %s (picked %v), want the release picked by hand", finished, s.InfoHash, s.Picked)
		}
		if err := p.Automatic(ctx, 1, 1); err != nil {
			t.Fatal(err)
		}
		if s := startFirst(t, p); s.InfoHash != goodHash || s.Picked {
			t.Errorf("finished %v: playing %s (picked %v), want the automatic release", finished, s.InfoHash, s.Picked)
		}
		p.finder = NewFinder(p.store, fixedIndexer{}, discard())
		if s := startFirst(t, p); s.InfoHash != goodHash {
			t.Errorf("finished %v: opened again it plays %s, want the automatic release still", finished, s.InfoHash)
		}
	}
}

func TestAFinishedPickStillPlaysWhenNothingElseIsFound(t *testing.T) {
	ctx := context.Background()
	p, engine := pickedFirst(t, true)
	if err := p.Automatic(ctx, 1, 1); err != nil {
		t.Fatal(err)
	}
	if s := startFirst(t, p); s.InfoHash != otherHash || s.Picked {
		t.Errorf("playing %s (picked %v), want the finished copy, no longer as a pick", s.InfoHash, s.Picked)
	}
	if engine.wasDeleted(otherHash) {
		t.Error("the finished copy was deleted")
	}

	p, _ = pickedFirst(t, false)
	if err := p.Automatic(ctx, 1, 1); err != nil {
		t.Fatal(err)
	}
	if s, err := p.Start(ctx, askFor(1)); err == nil {
		t.Errorf("playing %s, want to hear that nothing was found", s.InfoHash)
	}
}

func TestAForgottenPickDoesNotLoosenTheChosenAudio(t *testing.T) {
	ctx := context.Background()
	p, _ := pickedFirst(t, true)
	if err := p.store.SetAnimePref(ctx, 1, "audio.prefer", "dub"); err != nil {
		t.Fatal(err)
	}
	if p.SavedAudio(ctx, 1, 1) {
		t.Fatal("a pick follows the show's audio")
	}
	if err := p.Automatic(ctx, 1, 1); err != nil {
		t.Fatal(err)
	}
	if !p.SavedAudio(ctx, 1, 1) {
		t.Fatal("after the pick is forgotten the show's dub no longer counts")
	}
	ask := askFor(1)
	ask.AudioChosen, ask.Prefs.Audio = true, "dub"
	if s, err := p.Start(ctx, ask); err == nil {
		t.Errorf("playing %s, a Japanese copy, though the dub was chosen", s.InfoHash)
	}
}

func TestChangedRulesChooseTheReadiedEpisodeAgain(t *testing.T) {
	ctx := context.Background()
	first := release(goodHash, "[Best] Sousou no Frieren - 02 [1080p].mkv", 90)
	second := release(otherHash, "[Second] Sousou no Frieren - 02 [1080p].mkv", 80)
	readied := func(t *testing.T) (*Playback, *fakeEngine) {
		t.Helper()
		engine := newFakeEngine()
		p := withFetcher(newPlayback(t, engine, []indexer.Torrent{first, second}))
		if _, err := p.ReadyNext(ctx, 1, 1); err != nil {
			t.Fatal(err)
		}
		if rec, _, _ := p.store.TorrentForEpisode(ctx, 1, "2"); rec.InfoHash != goodHash {
			t.Fatalf("readied %s", rec.InfoHash)
		}
		if err := p.store.SetSetting(ctx, "release.avoid_groups", `["Best"]`); err != nil {
			t.Fatal(err)
		}
		return p, engine
	}
	avoiding := func() PlayRequest {
		ask := askFor(2)
		ask.Prefs.AvoidGroups = []string{"Best"}
		return ask
	}

	p, engine := readied(t)
	p.prefetch.PrefsChanged()
	s, err := p.Start(ctx, avoiding())
	if err != nil || s.InfoHash != otherHash {
		t.Fatalf("playing %+v (%v), want the group that isn't avoided", s, err)
	}
	if !engine.wasDeleted(goodHash) {
		t.Error("the start loaded for the old choice was left behind")
	}

	p, _ = readied(t)
	p.prefetch.PrefsChanged()
	if _, err := p.ReadyNext(ctx, 1, 1); err != nil {
		t.Fatal(err)
	}
	if rec, _, _ := p.store.TorrentForEpisode(ctx, 1, "2"); rec.InfoHash != otherHash {
		t.Errorf("readied %s after the change, want the group that isn't avoided", rec.InfoHash)
	}

	p, engine = readied(t)
	if err := p.store.SetCacheBytes(ctx, goodHash, 0, 1<<30, true); err != nil {
		t.Fatal(err)
	}
	engine.finished[goodHash] = true
	p.prefetch.PrefsChanged()
	if s, err := p.Start(ctx, avoiding()); err != nil || s.InfoHash != goodHash {
		t.Errorf("playing %+v (%v), want the episode that is already whole", s, err)
	}

	p, engine = readied(t)
	p.prefetch.PrefsChanged()
	time.Sleep(1100 * time.Millisecond)
	rec, _, _ := p.store.TorrentForEpisode(ctx, 1, "2")
	if err := p.store.MarkReadied(ctx, rec.InfoHash, time.Now().Unix()); err != nil {
		t.Fatal(err)
	}
	if s, err := p.Start(ctx, askFor(2)); err != nil || s.InfoHash != goodHash || slices.Contains(engine.added, otherHash) {
		t.Errorf("playing %+v (%v), want the release readied under the new rules", s, err)
	}
}
