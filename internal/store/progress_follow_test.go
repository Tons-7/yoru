package store

import (
	"context"
	"slices"
	"testing"
	"time"
)

func watchingAt(t *testing.T, s *Store, status string, progress int, updated int) {
	t.Helper()
	if _, err := s.ImportList(context.Background(), nil,
		[]Entry{{ID: 1, AnimeID: 1, Status: &status, Progress: progress, UpdatedAt: updated}}, ImportMerge); err != nil {
		t.Fatal(err)
	}
}

func watchedRows(t *testing.T, s *Store) int {
	t.Helper()
	return count(t, s, `SELECT count(*) FROM playback WHERE anime_id = 1 AND watched = 1`)
}

func resumeKey(t *testing.T, s *Store) string {
	t.Helper()
	page, err := s.ContinueWatching(context.Background(), Paging{Page: 1, PerPage: 50})
	if err != nil {
		t.Fatal(err)
	}
	if len(page.Items) == 0 {
		return ""
	}
	if r := page.Items[0].Resume; r != nil && r.Position > 0 {
		return r.EpKey
	}
	return "next"
}

func TestProgressLoweredElsewhereClearsTheTicksAbove(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedCatalogue(t, s, 1, "FINISHED", 12)
	watchingAt(t, s, "CURRENT", 3, 1000)
	for _, ep := range []string{"1", "2", "3"} {
		playThrough(t, s, 1, ep, 0, 1400, 1400)
	}
	playThrough(t, s, 1, "4", 0, 500, 1400)

	watchingAt(t, s, "CURRENT", 1, 900)
	if n := watchedRows(t, s); n != 3 {
		t.Fatalf("an older answer cleared ticks: %d left, want 3", n)
	}
	watchingAt(t, s, "CURRENT", 1, 2000)
	if n := watchedRows(t, s); n != 1 {
		t.Errorf("%d ticks left, want only episode 1", n)
	}
	if n := count(t, s, `SELECT CAST(position_s AS INTEGER) FROM playback WHERE ep_key = '4'`); n != 500 {
		t.Errorf("the half-watched episode moved to %d", n)
	}

	if _, newly, err := s.SavePlaybackFinished(ctx, PlaybackState{AnimeID: 1, EpKey: "2", Position: 1400, Duration: 1400, Played: 10}); err != nil || newly {
		t.Errorf("a jump to the end counted: %v, %v", newly, err)
	}
}

func TestProgressLoweredOnMyAnimeListClearsTheTicksAbove(t *testing.T) {
	s := newTestStore(t)
	seedCatalogue(t, s, 1, "FINISHED", 12)
	watchingAt(t, s, "CURRENT", 2, 1000)
	playThrough(t, s, 1, "1", 0, 1400, 1400)
	playThrough(t, s, 1, "2", 0, 1400, 1400)
	since := int64(count(t, s, `SELECT local_updated_at FROM list_entry WHERE anime_id = 1`))
	if ok, err := s.ApplyRemote(context.Background(), RemoteEntry{AnimeID: 1, Status: "CURRENT", Progress: 1,
		Updated: time.Now().Add(time.Hour), Since: since}); err != nil || !ok {
		t.Fatalf("applied %v, %v", ok, err)
	}
	if n := watchedRows(t, s); n != 1 {
		t.Errorf("%d ticks left, want 1", n)
	}
}

func TestARewatchStartedElsewhereStartsOver(t *testing.T) {
	s := newTestStore(t)
	seedCatalogue(t, s, 1, "FINISHED", 2)
	watchingAt(t, s, "COMPLETED", 2, 1000)
	playThrough(t, s, 1, "1", 0, 1400, 1400)
	playThrough(t, s, 1, "2", 0, 1400, 1400)
	watchingAt(t, s, "REPEATING", 0, 2000)
	if n := watchedRows(t, s); n != 0 {
		t.Errorf("%d episodes still ticked in the new viewing", n)
	}
	eps, err := s.Episodes(context.Background(), 1)
	if err != nil {
		t.Fatal(err)
	}
	for _, e := range eps {
		if e.Watched {
			t.Errorf("episode %d is listed as watched", e.Number)
		}
	}
}

func TestARewatchStartedElsewhereIsInContinue(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedCatalogue(t, s, 1, "FINISHED", 12)
	watchingAt(t, s, "CURRENT", 0, 1000)
	for _, ep := range []string{"1", "2", "3"} {
		playThrough(t, s, 1, ep, 0, 1400, 1400)
	}
	playThrough(t, s, 1, "4", 0, 500, 1400)
	if err := s.SetListStatus(ctx, 1, "COMPLETED", -1); err != nil {
		t.Fatal(err)
	}
	if _, err := s.w.Exec(`UPDATE list_entry SET dirty = 0`); err != nil {
		t.Fatal(err)
	}
	later := int(time.Now().Add(time.Hour).Unix())
	watchingAt(t, s, "REPEATING", 0, later)
	if got := resumeKey(t, s); got != "next" {
		t.Errorf("Continue Watching offers %q, want the first episode", got)
	}
	watchingAt(t, s, "REPEATING", 1, later+10)
	if got := resumeKey(t, s); got != "next" {
		t.Errorf("after the first episode it offers %q, want the second", got)
	}
}

func TestLoweringProgressBringsBackAHalfWatchedEpisode(t *testing.T) {
	s := newTestStore(t)
	seedCatalogue(t, s, 1, "FINISHED", 12)
	watchingAt(t, s, "CURRENT", 1, 1000)
	playThrough(t, s, 1, "4", 0, 500, 1400)
	later := int(time.Now().Add(time.Hour).Unix())
	watchingAt(t, s, "CURRENT", 6, later)
	if got := resumeKey(t, s); got != "next" {
		t.Fatalf("at episode 6 it offers %q, want the next one", got)
	}
	watchingAt(t, s, "CURRENT", 3, later+10)
	if got := resumeKey(t, s); got != "4" {
		t.Errorf("back at 3 it offers %q, want the half-watched episode 4", got)
	}
}

func TestAnEpisodeFinishedElsewhereIsNoLongerHalfWatched(t *testing.T) {
	s := newTestStore(t)
	seedCatalogue(t, s, 1, "FINISHED", 12)
	watchingAt(t, s, "CURRENT", 4, 1000)
	playThrough(t, s, 1, "5", 0, 500, 1400)
	if got := resumeKey(t, s); got != "5" {
		t.Fatalf("resume = %q, want 5", got)
	}
	watchingAt(t, s, "CURRENT", 5, int(time.Now().Add(time.Minute).Unix()))
	if got := resumeKey(t, s); got != "next" {
		t.Errorf("resume = %q, want the next episode", got)
	}
}

func TestTickingALaterEpisodeLeavesNoOldHalfWatchedOne(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedCatalogue(t, s, 1, "FINISHED", 12)
	watchingAt(t, s, "CURRENT", 2, 1000)
	playThrough(t, s, 1, "3", 0, 500, 1400)
	if _, err := s.MarkWatched(ctx, 1, 5); err != nil {
		t.Fatal(err)
	}
	if got := resumeKey(t, s); got != "next" {
		t.Errorf("resume = %q, want episode 6 offered", got)
	}
	if err := s.Unwatch(ctx, 1, 3); err != nil {
		t.Fatal(err)
	}
	if got := resumeKey(t, s); got == "" {
		t.Error("undoing the tick hid the show")
	}
}

func TestUndoingATickKeepsTheShowInContinue(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedCatalogue(t, s, 1, "FINISHED", 12)
	watchingAt(t, s, "CURRENT", 4, 1000)
	playThrough(t, s, 1, "5", 0, 300, 1400)
	if _, err := s.MarkWatched(ctx, 1, 5); err != nil {
		t.Fatal(err)
	}
	if err := s.Unwatch(ctx, 1, 5); err != nil {
		t.Fatal(err)
	}
	if got := resumeKey(t, s); got == "" {
		t.Error("the show left Continue watching")
	}
}

func TestBackFromCompletedReturnsToContinue(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedCatalogue(t, s, 1, "FINISHED", 12)
	watchingAt(t, s, "CURRENT", 4, 1000)
	playThrough(t, s, 1, "5", 0, 300, 1400)
	for _, status := range []string{"COMPLETED", StatusCurrent} {
		if err := s.SetListStatus(ctx, 1, status, -1); err != nil {
			t.Fatal(err)
		}
	}
	if got := resumeKey(t, s); got != "5" {
		t.Errorf("resume = %q, want episode 5 where it was", got)
	}
}

func TestADroppedShowLeavesContinue(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedCatalogue(t, s, 1, "FINISHED", 12)
	watchingAt(t, s, "CURRENT", 2, 1000)
	playThrough(t, s, 1, "3", 0, 500, 1400)
	if err := s.SetListStatus(ctx, 1, "DROPPED", -1); err != nil {
		t.Fatal(err)
	}
	if got := resumeKey(t, s); got != "" {
		t.Errorf("a dropped show is still offered: %q", got)
	}
	if err := s.SetListStatus(ctx, 1, "PAUSED", -1); err != nil {
		t.Fatal(err)
	}
	if got := resumeKey(t, s); got != "3" {
		t.Errorf("a paused show lost its place: %q", got)
	}
}

func TestAShowWithNoPlayTimeKeepsItsPlaceInTheRow(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedCatalogue(t, s, 1, "FINISHED", 12)
	seedCatalogue(t, s, 2, "FINISHED", 12)
	for _, q := range []string{
		`INSERT INTO list_entry (id, anime_id, status, progress, remote_updated_at, local_updated_at)
		 VALUES (1, 1, 'CURRENT', 1, 0, 100), (2, 2, 'CURRENT', 1, 0, 200)`,
		`INSERT INTO playback (anime_id, ep_key, position_s, played_s, watched, play_count, last_played_at) VALUES (2, '1', 0, 0, 0, 0, 0)`,
	} {
		if _, err := s.w.ExecContext(ctx, q); err != nil {
			t.Fatal(err)
		}
	}
	page, err := s.ContinueWatching(ctx, Paging{Page: 1, PerPage: 50})
	if err != nil {
		t.Fatal(err)
	}
	if len(page.Items) != 2 || page.Items[0].ID != 2 {
		t.Errorf("order = %+v, want show 2 first", page.Items)
	}
	if _, err := s.FillUpNext(ctx); err != nil {
		t.Fatal(err)
	}
	items, err := s.UpNext(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if len(items) != 2 || items[0].AnimeID != 2 {
		t.Errorf("up next = %+v, want show 2 first", items)
	}
}

func TestWatchingAShowAddedAgainCounts(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedCatalogue(t, s, 1, "FINISHED", 12)
	watchingAt(t, s, "CURRENT", 1, 1000)
	playThrough(t, s, 1, "1", 0, 1400, 1400)
	if err := s.RemoveListEntry(ctx, 1); err != nil {
		t.Fatal(err)
	}

	finishes := func() int {
		n := 0
		for _, at := range []float64{10, 700, 1390, 1395, 1400} {
			_, newly, err := s.SavePlaybackFinished(ctx, PlaybackState{AnimeID: 1, EpKey: "1", Position: at, Duration: 1400, Played: 10})
			if err != nil {
				t.Fatal(err)
			}
			if newly {
				n++
			}
		}
		return n
	}
	if n := finishes(); n != 0 {
		t.Errorf("a show off the list counted %d times", n)
	}
	if err := s.SetListStatus(ctx, 1, StatusCurrent, -1); err != nil {
		t.Fatal(err)
	}
	if n := finishes(); n != 1 {
		t.Errorf("finished %d times, want once", n)
	}
	if _, err := s.MarkWatched(ctx, 1, 1); err != nil {
		t.Fatal(err)
	}
	if n := finishes(); n != 0 {
		t.Errorf("a replay counted %d times", n)
	}
}

func TestARewatchKeepsTheHoursInStatistics(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	play(t, s, 1, "1", 1400, 1400)
	if _, err := s.w.ExecContext(ctx, `UPDATE anime SET genres = '["Action"]' WHERE id = 1`); err != nil {
		t.Fatal(err)
	}
	before, err := s.Stats(ctx, time.Now())
	if err != nil {
		t.Fatal(err)
	}
	if err := s.SetListStatus(ctx, 1, StatusRepeating, -1); err != nil {
		t.Fatal(err)
	}
	after, err := s.Stats(ctx, time.Now())
	if err != nil {
		t.Fatal(err)
	}
	if len(before.Genres) != 1 || len(after.Genres) != 1 || after.Genres[0] != before.Genres[0] ||
		after.Shows != 1 || after.Episodes != before.Episodes || before.Episodes != 1 {
		t.Errorf("statistics went from %+v to %+v", before, after)
	}
}

func TestARemovedShowStopsDownloadingAndAlerting(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedCatalogue(t, s, 1, "RELEASING", 12)
	seedCatalogue(t, s, 2, "RELEASING", 12)
	for id, on := range map[int]string{1: "true", 2: "false"} {
		if err := s.SetListStatus(ctx, id, StatusCurrent, -1); err != nil {
			t.Fatal(err)
		}
		if err := s.SetAnimePref(ctx, id, "autodownload.enabled", on); err != nil {
			t.Fatal(err)
		}
		if err := s.RemoveListEntry(ctx, id); err != nil {
			t.Fatal(err)
		}
	}
	if n := count(t, s, `SELECT count(*) FROM anime_pref WHERE anime_id = 1 AND key = 'autodownload.enabled'`); n != 0 {
		t.Error("the removed show keeps downloading")
	}
	if n := count(t, s, `SELECT count(*) FROM anime_pref WHERE anime_id = 2 AND value = 'false'`); n != 1 {
		t.Error("a switch turned off on purpose was forgotten")
	}
}

func TestReplaceListUnfollowsWhatItRemoves(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedCatalogue(t, s, 1, "RELEASING", 12)
	seedCatalogue(t, s, 2, "RELEASING", 12)
	watchingAt(t, s, "CURRENT", 1, 1000)
	if err := s.SetFollow(ctx, 1, true); err != nil {
		t.Fatal(err)
	}
	status := "CURRENT"
	if _, err := s.ImportList(ctx, nil, []Entry{{ID: 2, AnimeID: 2, Status: &status, UpdatedAt: 2000}}, ImportReplace); err != nil {
		t.Fatal(err)
	}
	if n := count(t, s, `SELECT count(*) FROM list_entry WHERE anime_id = 1`); n != 0 {
		t.Fatal("show 1 should have left the list")
	}
	if n := count(t, s, `SELECT count(*) FROM follow WHERE anime_id = 1`); n != 0 {
		t.Error("a removed show still sends alerts")
	}
}

func TestAnotherAccountKeepsFavourites(t *testing.T) {
	for _, kept := range []bool{true, false} {
		st := favouriteStore(t)
		ctx := context.Background()
		if _, err := st.ApplyRemoteFavourites(ctx, []int{100}); err != nil {
			t.Fatal(err)
		}
		if kept {
			if err := st.KeepFavourites(ctx); err != nil {
				t.Fatal(err)
			}
		}
		if _, err := st.ApplyRemoteFavourites(ctx, []int{200}); err != nil {
			t.Fatal(err)
		}
		if fav, _, _ := favouriteRow(t, st, 100); (fav == 1) != kept {
			t.Errorf("favourite = %d with kept %v", fav, kept)
		}
	}
}

func TestTopScoredLeavesOutShowsOnlyOnMyAnimeList(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	if _, err := s.w.ExecContext(ctx, `
		INSERT INTO anime (id, title_romaji, synced_at) VALUES (-5, 'x', 0), (5, 'y', 0)`); err != nil {
		t.Fatal(err)
	}
	if _, err := s.w.ExecContext(ctx, `
		INSERT INTO list_entry (id, anime_id, status, score, remote_updated_at, local_updated_at)
		VALUES (1, -5, 'COMPLETED', 100, 0, 0), (2, 5, 'COMPLETED', 80, 0, 0)`); err != nil {
		t.Fatal(err)
	}
	ids, err := s.TopScored(ctx, 5)
	if err != nil || len(ids) != 1 || ids[0] != 5 {
		t.Errorf("top = %v, %v, want only 5", ids, err)
	}
}

func TestWatchingAnEpisodeDoesNotReorderTopScored(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedAnime(t, s, 1)
	seedAnime(t, s, 2)
	seedAnime(t, s, 3)
	if _, err := s.w.ExecContext(ctx, `
		INSERT INTO list_entry (id, anime_id, status, score, completed_at, remote_updated_at, local_updated_at)
		VALUES (1, 1, 'COMPLETED', 80, '2026-05-01', 0, 0), (2, 2, 'CURRENT', 80, NULL, 0, 0), (3, 3, 'COMPLETED', 80, '2026-07-01', 0, 0)`); err != nil {
		t.Fatal(err)
	}
	want := []int{3, 1, 2}
	if ids, err := s.TopScored(ctx, 5); err != nil || !slices.Equal(ids, want) {
		t.Fatalf("top = %v, %v, want %v", ids, err, want)
	}
	if _, err := s.w.ExecContext(ctx, `UPDATE list_entry SET local_updated_at = 99 WHERE anime_id = 2`); err != nil {
		t.Fatal(err)
	}
	if ids, _ := s.TopScored(ctx, 5); !slices.Equal(ids, want) {
		t.Errorf("after watching an episode top = %v, want %v as before", ids, want)
	}
}

func TestAPausedReplacementIsStillPinned(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedAnime(t, s, 1)
	if _, err := s.w.ExecContext(ctx, `
		INSERT INTO download_queue (anime_id, ep_key, episode, info_hash, state, queued_at) VALUES (1, '3', 3, 'ABC', 'paused', 1)`); err != nil {
		t.Fatal(err)
	}
	pins, err := s.QueuedPins(ctx, 1)
	if err != nil || pins["3"] != "abc" {
		t.Errorf("pins = %v, %v", pins, err)
	}
}
