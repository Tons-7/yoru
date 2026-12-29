package library

import (
	"errors"
	"fmt"
	"slices"
	"strings"
	"testing"
	"testing/synctest"
	"time"

	"yoru/internal/indexer"
	"yoru/internal/score"
	"yoru/internal/store"
	"yoru/internal/torrent"
)

func deadPackAndSmallOne() []indexer.Torrent {
	return []indexer.Torrent{
		release(otherHash, "[Dead] Show (01-12) [1080p][Batch]", 6),
		release(thirdHash, "[Alive] Show (01-12) [480p][Batch]", 34),
	}
}

func newPackLoop(t *testing.T) *slowLoop {
	t.Helper()
	l := newSlowLoop(t, deadPackAndSmallOne()...)
	var files []torrent.File
	for n := 1; n <= 12; n++ {
		files = append(files, torrent.File{Name: fmt.Sprintf("Show/Show - %02d.mkv", n), Length: 1 << 30})
	}
	l.engine.packs = map[string][]torrent.File{otherHash: files, thirdHash: files}
	return l
}

func TestASilentPackIsLeftForOneThatWorksInTheSameTry(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		l := newPackLoop(t)
		l.engine.stuck[otherHash] = true
		l.engine.finish(thirdHash)

		took, err := l.run(t, "")
		if err != nil {
			t.Fatalf("after %s: %v", took, err)
		}
		if got := l.source(t); got != thirdHash {
			t.Errorf("episode 2 is from %s, want the pack that sends", got)
		}
		if took > prefetchWarmCap+time.Minute {
			t.Errorf("took %s, want one wait on the silent pack", took)
		}
		if _, deleted := l.engine.lists(); !slices.Equal(deleted, []string{otherHash}) {
			t.Errorf("deleted %v, want the silent pack let go", deleted)
		}
	})
}

func TestTheNextEpisodesDoNotWaitOnAPackThatWasSilent(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		l := newPackLoop(t)
		l.engine.stuck[otherHash] = true
		l.engine.finish(thirdHash)
		if _, err := l.run(t, ""); err != nil {
			t.Fatal(err)
		}

		start := time.Now()
		if err := l.DownloadRelease(t.Context(), 1, 3, 1, score.DefaultPreferences(), queueStall, ""); err != nil {
			t.Fatal(err)
		}
		if took := time.Since(start); took > time.Minute {
			t.Errorf("episode 3 took %s, want it to go straight to the pack that sends", took)
		}
		if added, _ := l.engine.lists(); slices.Contains(added[2:], otherHash) {
			t.Errorf("added %v; the silent pack was tried again for episode 3", added)
		}

		restarted := func() *Prefetcher {
			p := NewPrefetcher(l.st, nil, nil, discard())
			p.RecallSilent(t.Context())
			return p
		}
		if p := restarted(); !p.ruledOut(otherHash) || p.ruledOut(thirdHash) {
			t.Error("after a restart the silent pack is tried first again")
		}

		time.Sleep(silentForget)
		if l.ruledOut(otherHash) || restarted().ruledOut(otherHash) {
			t.Error("the pack is still passed over after its time; its seeders may be back")
		}
	})
}

func TestReleasesAreNotBlamedWhenNothingAnswers(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		l := newPackLoop(t)
		l.engine.stuck[otherHash], l.engine.stuck[thirdHash] = true, true

		_, err := l.run(t, "")
		if !errors.Is(err, ErrSeedersSilent) || !swarmFailure(err) {
			t.Fatalf("download said %v, want silence so that it is tried again", err)
		}
		if l.ruledOut(otherHash) || l.ruledOut(thirdHash) {
			t.Error("a release was passed over though nothing at all came in; the connection may be down")
		}
		if got := l.source(t); got != thirdHash {
			t.Errorf("recorded %q, want the last release tried kept for the later try", got)
		}
		if !l.engine.isPausedHash(thirdHash) {
			t.Error("the silent release was left fetching between tries")
		}
	})
}

func TestAnEpisodeAlreadyOnADeadPackMovesToASmallerOne(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		l := newPackLoop(t)
		l.holdSlow(t, false)
		l.engine.progress = map[int][]int64{50: {0}}
		l.engine.finish(thirdHash)

		took, err := l.run(t, "")
		if err != nil {
			t.Fatalf("after %s: %v", took, err)
		}
		if got := l.source(t); got != thirdHash {
			t.Errorf("episode 2 is from %s, want the pack that sends", got)
		}
		if took > slowWindow+time.Minute {
			t.Errorf("took %s, want it to move once the window passed", took)
		}
	})
}

func TestADownloadThatHasSomeIsNotTradedForASmallerOne(t *testing.T) {
	l := newPackLoop(t)
	ctx, prefs := t.Context(), score.DefaultPreferences()
	if l.alternative(ctx, 1, 2, 1, prefs, otherHash) {
		t.Error("a slow 1080p download would be traded for 480p")
	}
	if !l.replacement(ctx, 1, 2, 1, prefs, otherHash, true) {
		t.Error("a 1080p download that never sent anything has no way out")
	}
}

func TestAReleasePickedByHandStaysWhenItIsSilent(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		l := newPackLoop(t)
		l.engine.stuck[otherHash] = true
		l.engine.finish(thirdHash)

		if _, err := l.run(t, otherHash); !errors.Is(err, ErrSeedersSilent) {
			t.Fatalf("download said %v, want the picked release to be the one that is silent", err)
		}
		rec, _, err := l.st.TorrentForEpisode(t.Context(), 1, "2")
		if err != nil || !strings.EqualFold(rec.InfoHash, otherHash) || !rec.Manual {
			t.Errorf("recorded %+v, %v; want the release you picked", rec, err)
		}
		if l.ruledOut(otherHash) {
			t.Error("the picked release was passed over")
		}
	})
}

func TestASilentPackOtherEpisodesUseIsNotDeleted(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		l := newPackLoop(t)
		if err := l.st.RecordTorrent(t.Context(), store.TorrentRecord{InfoHash: otherHash, EngineID: 50,
			Name: "[Dead] Show (01-12) [1080p][Batch]", AnimeID: 1, EpKey: "4", FilePath: "Show - 04.mkv", FileIndex: 3, TotalSize: 100}); err != nil {
			t.Fatal(err)
		}
		l.engine.ids[50] = otherHash
		l.engine.stuck[otherHash] = true
		l.engine.finish(thirdHash)

		if _, err := l.run(t, ""); err != nil {
			t.Fatal(err)
		}
		if _, deleted := l.engine.lists(); slices.Contains(deleted, otherHash) {
			t.Error("the pack was deleted with another episode in it")
		}
		if got := l.source(t); got != thirdHash {
			t.Errorf("episode 2 is from %s, want the pack that sends", got)
		}
	})
}
