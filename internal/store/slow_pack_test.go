package store

import (
	"errors"
	"testing"
	"time"
)

func TestStartingAnEpisodeClearsItsRetryTime(t *testing.T) {
	s, ctx := rideAlongQueue(t)
	if _, ok, err := s.ClaimQueued(ctx, 100, "3"); err != nil || !ok {
		t.Fatalf("claim 3: %v %v", ok, err)
	}
	if err := s.Defer(ctx, 100, "3", errors.New("no peers"), time.Now().Add(-time.Minute)); err != nil {
		t.Fatal(err)
	}
	if next, ok, err := s.NextQueued(ctx); err != nil || !ok || next.Episode != 3 {
		t.Fatalf("next %+v %v %v, want episode 3", next, ok, err)
	}
	if n := count(t, s, `SELECT count(*) FROM download_queue WHERE retry_at IS NOT NULL`); n != 0 {
		t.Fatalf("%d started rows still say when they try again", n)
	}
}

func TestAFreedSlotSkipsEpisodesSetToTheSlowPack(t *testing.T) {
	s, ctx := rideAlongQueue(t)
	if _, err := s.w.Exec(`DELETE FROM download_queue WHERE anime_id = 100 AND state = 'pending'`); err != nil {
		t.Fatal(err)
	}
	seedCatalogue(t, s, 200, "FINISHED", 12)
	seedCatalogue(t, s, 300, "FINISHED", 12)
	if _, err := s.Enqueue(ctx, 200, 1, []int{1}); err != nil {
		t.Fatal(err)
	}
	if _, err := s.SetQueuedRelease(ctx, 200, "1", "pack", "pack"); err != nil {
		t.Fatal(err)
	}
	if err := s.RecordTorrent(ctx, TorrentRecord{InfoHash: "pack", EngineID: 1, Name: "pack", AnimeID: 300, EpKey: "1",
		FileIndex: 5, FilePath: "old.mkv", TotalSize: 100}); err != nil {
		t.Fatal(err)
	}
	if _, err := s.w.Exec(`UPDATE torrent_file SET selected = 0 WHERE anime_id = 300`); err != nil {
		t.Fatal(err)
	}
	if _, err := s.Enqueue(ctx, 300, 1, []int{2}); err != nil {
		t.Fatal(err)
	}
	next, ok, err := s.NextQueued(ctx, "pack")
	if err != nil || !ok || next.AnimeID != 300 {
		t.Fatalf("next %+v %v %v; want show 300 (only an old, unselected file in the pack), not show 200 set to the slow pack", next, ok, err)
	}
	if next, ok, _ := s.NextQueued(ctx, "pack"); ok {
		t.Fatalf("%+v set to the slow pack took the freed slot", next)
	}
}

func TestAFreedSlotSkipsShowsInTheSlowPack(t *testing.T) {
	s, ctx := rideAlongQueue(t)
	seedCatalogue(t, s, 200, "FINISHED", 12)
	if _, err := s.Enqueue(ctx, 200, 1, []int{1}); err != nil {
		t.Fatal(err)
	}
	if next, ok, err := s.NextQueued(ctx, "PACK"); err != nil || !ok || next.AnimeID != 200 {
		t.Fatalf("next %+v %v %v, want the other show", next, ok, err)
	}
	if next, ok, _ := s.NextQueued(ctx, "pack"); ok {
		t.Fatalf("episode %d of the slow pack's show took the freed slot", next.Episode)
	}
	if next, ok, err := s.NextQueued(ctx); err != nil || !ok || next.Episode != 3 {
		t.Fatalf("without a slow pack: %+v %v %v, want episode 3", next, ok, err)
	}
}

func TestAFreedSlotStillStartsEpisodesOfTheShowThatComeFromElsewhere(t *testing.T) {
	s, ctx := rideAlongQueue(t)
	if _, err := s.Enqueue(ctx, 100, 1, []int{4, 5, 6}); err != nil {
		t.Fatal(err)
	}
	if err := s.RecordTorrent(ctx, TorrentRecord{InfoHash: "single", EngineID: 2, Name: "single", AnimeID: 100, EpKey: "5",
		FileIndex: 0, FilePath: "5.mkv", TotalSize: 100}); err != nil {
		t.Fatal(err)
	}
	if _, err := s.SetQueuedRelease(ctx, 100, "6", "other", "other"); err != nil {
		t.Fatal(err)
	}
	var started []int
	for {
		next, ok, err := s.NextQueued(ctx, "pack")
		if err != nil {
			t.Fatal(err)
		}
		if !ok {
			break
		}
		started = append(started, next.Episode)
	}
	if len(started) != 2 || started[0] != 5 || started[1] != 6 {
		t.Fatalf("started %v; want 5 (its own release) and 6 (set to another), not 3 (in the slow pack) or 4 (would look for one)", started)
	}
}
