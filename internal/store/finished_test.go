package store

import (
	"context"
	"testing"
	"time"
)

func TestCompletedByHandFillsTheEpisodesAndGivesThemBack(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedCatalogue(t, s, 1, "FINISHED", 12)
	seedCatalogue(t, s, 2, "RELEASING", 12)
	seedCatalogue(t, s, 3, "FINISHED", 0)
	seedCatalogue(t, s, 4, "FINISHED", 12)

	for id, want := range map[int]int{1: 12, 2: 0, 3: 0} {
		if err := s.SetListStatus(ctx, id, "COMPLETED", -1); err != nil {
			t.Fatal(err)
		}
		if got := entryOf(t, s, id).Progress; got != want {
			t.Errorf("show %d completed by hand has progress %d, want %d", id, got, want)
		}
	}

	for ep := 1; ep <= 5; ep++ {
		if _, err := s.MarkWatched(ctx, 4, ep); err != nil {
			t.Fatal(err)
		}
	}
	for range 2 {
		if err := s.SetListStatus(ctx, 4, "COMPLETED", -1); err != nil {
			t.Fatal(err)
		}
	}
	if e := entryOf(t, s, 4); e.Progress != 12 || e.CompletedAt == "" {
		t.Errorf("completed at 5 of 12: %+v", e)
	}
	if err := s.SetListStatus(ctx, 4, "CURRENT", -1); err != nil {
		t.Fatal(err)
	}
	if e := entryOf(t, s, 4); e.Progress != 5 || e.CompletedAt != "" {
		t.Errorf("back to watching: %+v, want 5 episodes and no finish date", e)
	}
	seen, err := s.WatchedEpisodes(ctx, 4)
	if err != nil {
		t.Fatal(err)
	}
	if !seen[5] || seen[6] {
		t.Errorf("watched after undoing Completed: %v", seen)
	}
}

func TestAFinishedShowReopenedWaitsForItsLastEpisode(t *testing.T) {
	for _, status := range []string{"CURRENT", "PLANNING"} {
		s := newTestStore(t)
		ctx := context.Background()
		seedCatalogue(t, s, 1, "FINISHED", 12)
		if _, err := s.w.Exec(`INSERT INTO list_entry (id, anime_id, status, progress, completed_at, remote_updated_at, local_updated_at)
			VALUES (70, 1, 'COMPLETED', 12, '2020-05-01', 0, 1)`); err != nil {
			t.Fatal(err)
		}
		if err := s.SetListStatus(ctx, 1, status, -1); err != nil {
			t.Fatal(err)
		}
		if _, err := s.MarkWatched(ctx, 1, 1); err != nil {
			t.Fatal(err)
		}
		if e := entryOf(t, s, 1); e.Status != status || e.CompletedAt != "2020-05-01" {
			t.Errorf("%s after episode 1: %+v", status, e)
		}
		if _, err := s.MarkWatched(ctx, 1, 12); err != nil {
			t.Fatal(err)
		}
		if e := entryOf(t, s, 1); e.Status != "COMPLETED" || e.CompletedAt != "2020-05-01" {
			t.Errorf("%s after episode 12: %+v", status, e)
		}
	}
}

func TestPullingFinishedShowsUsesTheirOwnDates(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	for id := 1; id <= 4; id++ {
		seedCatalogue(t, s, id, "FINISHED", 12)
	}
	if _, err := s.w.Exec(`INSERT INTO list_entry (id, anime_id, status, progress, remote_updated_at, local_updated_at)
		VALUES (70, 3, 'COMPLETED', 12, 0, 1), (71, 4, 'CURRENT', 11, 0, 1)`); err != nil {
		t.Fatal(err)
	}
	updated := time.Date(2024, 3, 9, 12, 0, 0, 0, time.Local)
	for id, r := range map[int]RemoteEntry{
		1: {Finished: "2017-10-00"},
		2: {},
		3: {Score: 80, Since: 10},
		4: {Since: 10},
	} {
		r.AnimeID, r.Status, r.Progress, r.Updated = id, "COMPLETED", 12, updated
		if _, err := s.ApplyRemote(ctx, r); err != nil {
			t.Fatal(err)
		}
	}
	for id, want := range map[int]string{1: "2017-10-00", 2: "", 3: "", 4: "2024-03-09"} {
		if got := entryOf(t, s, id).CompletedAt; got != want {
			t.Errorf("show %d finished %q, want %q", id, got, want)
		}
	}
}

func TestAnOlderListFileKeepsARewatch(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedCatalogue(t, s, 1, "FINISHED", 12)
	if _, err := s.w.Exec(`INSERT INTO list_entry (id, anime_id, status, progress, repeat_count, completed_at, remote_updated_at, local_updated_at)
		VALUES (70, 1, 'REPEATING', 3, 1, '2020-05-01', 0, 1)`); err != nil {
		t.Fatal(err)
	}
	older := ExportEntry{AnimeID: 1, Status: "COMPLETED", Progress: 12, Repeat: 1, CompletedAt: "2020-05-01"}
	if _, err := s.ImportEntries(ctx, []ExportEntry{older}); err != nil {
		t.Fatal(err)
	}
	if e := entryOf(t, s, 1); e.Status != StatusRepeating || e.Progress != 3 || e.Dirty {
		t.Errorf("after an older file: %+v", e)
	}
	newer := older
	newer.Repeat = 2
	if _, err := s.ImportEntries(ctx, []ExportEntry{newer}); err != nil {
		t.Fatal(err)
	}
	if e := entryOf(t, s, 1); e.Status != "COMPLETED" || e.Progress != 12 || e.Repeat != 2 {
		t.Errorf("after a newer file: %+v", e)
	}
}
