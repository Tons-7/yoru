package store

import (
	"context"
	"testing"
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
