package store

import (
	"context"
	"slices"
	"testing"
)

func markAndUndo(t *testing.T, s *Store, animeID, episode int) {
	t.Helper()
	ctx := context.Background()
	before, err := s.BeforeMark(ctx, animeID, episode)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := s.MarkWatched(ctx, animeID, episode); err != nil {
		t.Fatal(err)
	}
	if err := s.UndoMark(ctx, animeID, episode, before); err != nil {
		t.Fatal(err)
	}
}

func TestUndoOfAMarkKeepsRealProgress(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedShow(t, s, 1, 12)
	seedShow(t, s, 2, 12)
	if err := s.SetListStatus(ctx, 1, "CURRENT", -1); err != nil {
		t.Fatal(err)
	}
	if _, err := s.MarkWatched(ctx, 1, 3); err != nil {
		t.Fatal(err)
	}
	if err := s.SetListStatus(ctx, 1, "PAUSED", -1); err != nil {
		t.Fatal(err)
	}
	playThrough(t, s, 1, "4", 0, 300, 1400)
	playThrough(t, s, 1, "7", 0, 500, 1400)
	for _, p := range []Pick{{1, 5}, {1, 7}, {2, 1}} {
		if _, err := s.AddUpNext(ctx, p.AnimeID, p.Episode); err != nil {
			t.Fatal(err)
		}
	}

	markAndUndo(t, s, 1, 7)

	got := entryOf(t, s, 1)
	if got.Progress != 3 || got.Status != "PAUSED" {
		t.Errorf("after undo the list says %s at %d, want PAUSED at 3", got.Status, got.Progress)
	}
	points := map[string]float64{}
	rows, err := s.r.Query(`SELECT ep_key, position_s FROM playback WHERE anime_id = 1 AND watched = 0 AND dismissed = 0`)
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()
	for rows.Next() {
		var ep string
		var at float64
		if err := rows.Scan(&ep, &at); err != nil {
			t.Fatal(err)
		}
		points[ep] = at
	}
	if points["4"] != 300 || points["7"] != 500 {
		t.Errorf("places to resume = %v, want 4 at 300 and 7 at 500", points)
	}
	items, err := s.UpNext(ctx)
	if err != nil {
		t.Fatal(err)
	}
	var line []Pick
	for _, it := range items {
		line = append(line, Pick{it.AnimeID, it.Episode})
	}
	if !slices.Equal(line, []Pick{{1, 5}, {1, 7}, {2, 1}}) {
		t.Errorf("Up next = %v after undo", line)
	}
}

func TestUndoOfTheLastEpisodeRestoresTheRewatch(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedShow(t, s, 1, 12)
	for _, status := range []string{"COMPLETED", "REPEATING"} {
		if err := s.SetListStatus(ctx, 1, status, -1); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := s.MarkWatched(ctx, 1, 10); err != nil {
		t.Fatal(err)
	}
	was := entryOf(t, s, 1)

	markAndUndo(t, s, 1, 12)

	got := entryOf(t, s, 1)
	if got.Status != "REPEATING" || got.Progress != 10 || got.Repeat != was.Repeat || got.CompletedAt != was.CompletedAt {
		t.Errorf("entry = %+v, want it as it was: %+v", got, was)
	}
}

func TestUndoOfAnOlderMarkDoesNotRaiseProgress(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedShow(t, s, 1, 12)
	if _, err := s.MarkWatched(ctx, 1, 6); err != nil {
		t.Fatal(err)
	}
	before, err := s.BeforeMark(ctx, 1, 5)
	if err != nil {
		t.Fatal(err)
	}
	if err := s.Unwatch(ctx, 1, 3); err != nil {
		t.Fatal(err)
	}
	if err := s.UndoMark(ctx, 1, 5, before); err != nil {
		t.Fatal(err)
	}
	if got := entryOf(t, s, 1); got.Progress != 2 {
		t.Errorf("progress = %d, want the lower 2 kept", got.Progress)
	}
}

func TestAHalfPlayedEpisodeMarkedByHandReadsAsWatched(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	play(t, s, 1, "3", 300, 1400)
	finished := func() bool {
		t.Helper()
		page, err := s.History(ctx, Paging{Page: 1, PerPage: 50})
		if err != nil || len(page.Items) != 1 {
			t.Fatalf("history = %+v, %v", page.Items, err)
		}
		return page.Items[0].Finished
	}
	if finished() {
		t.Fatal("a half-played episode reads as watched before it is marked")
	}
	if _, err := s.MarkWatched(ctx, 1, 3); err != nil {
		t.Fatal(err)
	}
	if !finished() {
		t.Error("history still offers the minutes left after marking it watched")
	}
	playThrough(t, s, 1, "3", 300, 330, 1400)
	if finished() {
		t.Error("playing it again no longer shows the minutes left")
	}
}
