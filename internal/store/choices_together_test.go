package store

import (
	"context"
	"testing"
)

func TestTheCleanUpSparesTheFinishedCopyAndARewatchNotOpenedYet(t *testing.T) {
	s := replacedEpisode(t, false)
	ctx := context.Background()
	waiting, err := s.StillToWatch(ctx)
	if err != nil || !waiting["old"] {
		t.Errorf("spared %v (%v), want the finished copy while the better one loads", waiting, err)
	}
	s.SetCacheBytes(ctx, "new", 0, 100, true)
	if waiting, _ = s.StillToWatch(ctx); waiting["old"] || !waiting["new"] {
		t.Errorf("spared %v, want only the better copy once it is whole", waiting)
	}
	if _, err := s.w.Exec(`INSERT INTO playback (anime_id, ep_key, position_s, watched, last_played_at) VALUES (1, '5', 0, 1, 1)`); err != nil {
		t.Fatal(err)
	}
	if waiting, _ = s.StillToWatch(ctx); waiting["new"] {
		t.Error("an episode watched long ago is spared")
	}
	if _, err := s.w.Exec(`UPDATE playback SET watched = 0`); err != nil {
		t.Fatal(err)
	}
	if waiting, _ = s.StillToWatch(ctx); !waiting["new"] {
		t.Error("an episode loaded ahead for a rewatch is not spared")
	}
}

func TestABetterCopyResumedAfterAStopIsTheChoiceAgain(t *testing.T) {
	s := replacedEpisode(t, true)
	ctx := context.Background()
	if err := s.EnqueueRelease(ctx, 1, 1, 5, "new", "new"); err != nil {
		t.Fatal(err)
	}
	if _, err := s.KeepDownload(ctx, "new", true); err != nil {
		t.Fatal(err)
	}
	if _, err := s.Dequeue(ctx, 1, "5"); err != nil {
		t.Fatal(err)
	}
	if got, _, _ := s.PlayableForEpisode(ctx, 1, "5"); got.InfoHash != "old" {
		t.Fatalf("stopped, it plays %q", got.InfoHash)
	}
	if n, err := s.SetReleaseQueuedPaused(ctx, "new", -1, false); err != nil || n == 0 {
		t.Fatalf("resume: %d %v", n, err)
	}
	if got, _, _ := s.PlayableForEpisode(ctx, 1, "5"); got.InfoHash != "new" || !got.Picked {
		t.Errorf("resumed, it plays %q (picked %v), want the better copy", got.InfoHash, got.Picked)
	}
}

func TestLettingGoOfAPickForgetsItEverywhere(t *testing.T) {
	s := replacedEpisode(t, true)
	ctx := context.Background()
	if err := s.EnqueueRelease(ctx, 1, 1, 5, "new", "new"); err != nil {
		t.Fatal(err)
	}
	if held, err := s.ShowTorrents(ctx, 1); err != nil || !held["new"] {
		t.Fatalf("held %v (%v)", held, err)
	}
	if err := s.LetGoOfPick(ctx, 1, "5"); err != nil {
		t.Fatal(err)
	}
	if held, _ := s.ShowTorrents(ctx, 1); held["new"] {
		t.Error("the forgotten pick is still held for the show")
	}
	if rec, _, _ := s.TorrentForEpisode(ctx, 1, "5"); rec.Manual {
		t.Error("the release still counts as chosen by hand")
	}
	if name := s.QueuedRelease(ctx, 1, "5"); name != "" {
		t.Errorf("the line still asks for %q", name)
	}
}
