package store

import (
	"context"
	"errors"
	"slices"
	"strings"
	"testing"
	"time"
)

func replacedEpisode(t *testing.T, picked bool) *Store {
	t.Helper()
	s := newTestStore(t)
	ctx := context.Background()
	seedAnime(t, s, 1)
	if err := s.RecordTorrent(ctx, TorrentRecord{
		InfoHash: "old", EngineID: 1, Name: "old", AnimeID: 1, EpKey: "5", FilePath: "5.mkv", TotalSize: 100,
	}); err != nil {
		t.Fatal(err)
	}
	s.SetCacheBytes(ctx, "old", 0, 100, true)
	if err := s.RecordTorrent(ctx, TorrentRecord{
		InfoHash: "new", EngineID: 2, Name: "new", AnimeID: 1, EpKey: "5", FilePath: "5.mkv", TotalSize: 100,
		Manual: picked, Picked: picked,
	}); err != nil {
		t.Fatal(err)
	}
	s.SetCacheBytes(ctx, "new", 0, 10, false)
	return s
}

func TestAnUnfinishedReplacementDoesNotHideTheFinishedCopy(t *testing.T) {
	s := replacedEpisode(t, false)
	ctx := context.Background()

	got, ok, err := s.PlayableForEpisode(ctx, 1, "5")
	if err != nil || !ok || got.InfoHash != "old" {
		t.Fatalf("plays %q (%v %v), want the finished old copy while the replacement is at 10%%", got.InfoHash, ok, err)
	}

	s.SetCacheBytes(ctx, "new", 0, 100, true)
	got, _, _ = s.PlayableForEpisode(ctx, 1, "5")
	if got.InfoHash != "new" {
		t.Fatalf("plays %q, want the replacement once it is whole", got.InfoHash)
	}
}

func TestAReleasePickedByHandPlaysWhileItDownloads(t *testing.T) {
	s := replacedEpisode(t, true)
	ctx := context.Background()

	got, ok, err := s.PlayableForEpisode(ctx, 1, "5")
	if err != nil || !ok || got.InfoHash != "new" || !got.Picked {
		t.Fatalf("plays %q picked=%v (%v %v), want the release picked by hand, not the finished copy it replaces", got.InfoHash, got.Picked, ok, err)
	}
	if ready, err := s.SupersededReady(ctx, 1, "5", "old"); err != nil || ready {
		t.Fatalf("the finished copy would go while the pick is at 10%%: %v %v", ready, err)
	}
	finished, ok, err := s.FinishedForEpisode(ctx, 1, "5")
	if err != nil || !ok || finished.InfoHash != "old" || finished.Picked {
		t.Fatalf("finished copy = %q picked=%v (%v %v), want the old one to fall back on", finished.InfoHash, finished.Picked, ok, err)
	}
}

func TestAPackPickedForOneEpisodeIsNotPickedForTheNext(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedAnime(t, s, 1)
	record := func(r TorrentRecord) {
		t.Helper()
		r.AnimeID, r.TotalSize = 1, 100
		if err := s.RecordTorrent(ctx, r); err != nil {
			t.Fatal(err)
		}
	}
	record(TorrentRecord{InfoHash: "pack", EngineID: 1, Name: "pack", EpKey: "3", FileIndex: 0, FilePath: "03.mkv", Manual: true, Picked: true})
	record(TorrentRecord{InfoHash: "old4", EngineID: 2, Name: "old4", EpKey: "4", FilePath: "04.mkv"})
	s.SetCacheBytes(ctx, "old4", 0, 100, true)
	record(TorrentRecord{InfoHash: "pack", EngineID: 1, Name: "pack", EpKey: "4", FileIndex: 1, FilePath: "04.mkv", Manual: true})

	if got, ok, _ := s.PlayableForEpisode(ctx, 1, "4"); !ok || got.InfoHash != "old4" || got.Picked {
		t.Fatalf("episode 4 plays %q picked=%v, want its finished copy: the pack was picked by hand for episode 3 only", got.InfoHash, got.Picked)
	}
	if got, _, _ := s.PlayableForEpisode(ctx, 1, "3"); got.InfoHash != "pack" || !got.Picked {
		t.Fatalf("episode 3 plays %q picked=%v, want the pack picked for it", got.InfoHash, got.Picked)
	}

	record(TorrentRecord{InfoHash: "pack", EngineID: 1, Name: "pack", EpKey: "3", FileIndex: 0, FilePath: "03.mkv", Manual: true})
	if got, _, _ := s.PlayableForEpisode(ctx, 1, "3"); !got.Picked {
		t.Fatal("recording the pick again without the flag dropped it")
	}
	record(TorrentRecord{InfoHash: "pack", EngineID: 1, Name: "pack", EpKey: "5", FileIndex: 0, FilePath: "03.mkv", Manual: true})
	if got, _, _ := s.PlayableForEpisode(ctx, 1, "5"); got.Picked {
		t.Fatal("a file moved to another episode kept the old episode's pick")
	}
}

func shownDownloads(t *testing.T, s *Store) string {
	t.Helper()
	items, err := s.DownloadStatus(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	parts, err := s.DownloadParts(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	var shown []string
	for _, d := range items {
		if len(parts[d.InfoHash]) != 1 {
			t.Fatalf("%s has parts %+v, want its one episode", d.InfoHash, parts[d.InfoHash])
		}
		shown = append(shown, d.InfoHash)
	}
	slices.Sort(shown)
	return strings.Join(shown, " ")
}

func TestTheFinishedCopyComesBackWhenABetterOneFailsOrIsStopped(t *testing.T) {
	ctx := context.Background()
	for name, c := range map[string]struct {
		stop  func(s *Store) error
		shown string
		plays string
	}{
		"still downloading": {func(s *Store) error { return nil }, "new", "new"},
		"waits for a later try": {func(s *Store) error {
			return s.Defer(ctx, 1, "5", errors.New("no peers"), time.Now().Add(time.Hour))
		}, "new", "new"},
		"failed": {func(s *Store) error {
			return s.FinishQueued(ctx, 1, "5", "new", errors.New("no peers"))
		}, "new old", "old"},
		"paused":                 {func(s *Store) error { _, err := s.SetQueuedPaused(ctx, 1, "5", true); return err }, "new old", "old"},
		"stopped":                {func(s *Store) error { _, err := s.Dequeue(ctx, 1, "5"); return err }, "new old", "old"},
		"the whole show stopped": {func(s *Store) error { _, err := s.Dequeue(ctx, 1, ""); return err }, "new old", "old"},
		"stopped, then undone": {func(s *Store) error {
			if _, err := s.Dequeue(ctx, 1, "5"); err != nil {
				return err
			}
			return s.EnqueueRelease(ctx, 1, 1, 5, "NEW", "new")
		}, "new", "new"},
		"finished": {func(s *Store) error { return s.FinishQueued(ctx, 1, "5", "new", nil) }, "new", "new"},
		"failed, then played": {func(s *Store) error {
			if err := s.FinishQueued(ctx, 1, "5", "new", errors.New("no peers")); err != nil {
				return err
			}
			return s.PinPlaying(ctx, 1, "5", "new", 0)
		}, "new", "old"},
	} {
		s := replacedEpisode(t, true)
		if err := s.EnqueueRelease(ctx, 1, 1, 5, "new", "new"); err != nil {
			t.Fatal(err)
		}
		if _, ok, err := s.ClaimQueued(ctx, 1, "5"); err != nil || !ok {
			t.Fatalf("%s: claim: %v %v", name, ok, err)
		}
		if err := c.stop(s); err != nil {
			t.Fatalf("%s: %v", name, err)
		}
		if shown := shownDownloads(t, s); shown != c.shown {
			t.Errorf("%s: Downloads lists %q, want %q", name, shown, c.shown)
		}
		got, ok, err := s.PlayableForEpisode(ctx, 1, "5")
		if err != nil || !ok || got.InfoHash != c.plays {
			t.Errorf("%s: plays %q (%v %v), want %q", name, got.InfoHash, ok, err, c.plays)
		}
	}
}

func TestPlayingTheFinishedCopyLeavesTheStoppedOneAlone(t *testing.T) {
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
	old, _, err := s.PlayableForEpisode(ctx, 1, "5")
	if err != nil || old.InfoHash != "old" || !old.Aside {
		t.Fatalf("plays %+v (%v), want the finished copy beside the stopped one", old, err)
	}
	old.EngineID = 7
	if err := s.RecordTorrent(ctx, old); err != nil {
		t.Fatal(err)
	}
	if got, _, _ := s.TorrentForEpisode(ctx, 1, "5"); got.InfoHash != "new" {
		t.Errorf("the episode moved to %q", got.InfoHash)
	}
	if got, _, _ := s.PlayableForEpisode(ctx, 1, "5"); got.InfoHash != "old" || got.EngineID != 7 {
		t.Errorf("plays %+v, want the finished copy at its new place in the engine", got)
	}
	if gone, err := s.Superseded(ctx, 1, "5"); err != nil || !slices.Equal(gone, []string{"old"}) {
		t.Errorf("superseded %v (%v), want only the old copy", gone, err)
	}
	if ready, err := s.SupersededReady(ctx, 1, "5", "old"); err != nil || ready {
		t.Errorf("the finished copy would be deleted: %v %v", ready, err)
	}
	if files, err := s.DownloadFiles(ctx, "old"); err != nil || len(files) != 1 {
		t.Errorf("files of the copy that came back = %+v (%v), so it can't be removed", files, err)
	}
	if err := s.DropTorrentCache(ctx, "new"); err != nil {
		t.Fatal(err)
	}
	if got, _, _ := s.TorrentForEpisode(ctx, 1, "5"); got.InfoHash != "old" {
		t.Errorf("with the stopped copy removed the episode has %q, want the finished one", got.InfoHash)
	}
}
