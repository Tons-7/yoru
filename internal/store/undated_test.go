package store

import (
	"context"
	"testing"
	"time"

	"yoru/internal/metadata"
)

func TestAShowThatLostItsNextDateIsNotOut(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedShow(t, s, 1, 12)
	seedShow(t, s, 2, 12)
	if _, err := s.w.Exec(`UPDATE anime SET status = 'RELEASING', next_episode = 6, next_airing_at = ?`,
		time.Now().Add(48*time.Hour).Unix()); err != nil {
		t.Fatal(err)
	}
	for id := 1; id <= 2; id++ {
		if _, err := s.MarkWatched(ctx, id, 5); err != nil {
			t.Fatal(err)
		}
		playThrough(t, s, id, "5", 0, 300, 1400)
	}
	if _, err := s.w.Exec(`UPDATE anime SET next_episode = NULL, next_airing_at = NULL`); err != nil {
		t.Fatal(err)
	}
	if _, err := s.w.Exec(`INSERT INTO local_file (path, size, modified, scanned_at, anime_id, episode) VALUES ('6.mkv', 1, 1, 1, 2, 6)`); err != nil {
		t.Fatal(err)
	}

	page, err := s.Library(ctx, LibraryFilter{}, Paging{Page: 1, PerPage: 10})
	if err != nil {
		t.Fatal(err)
	}
	history, err := s.History(ctx, Paging{Page: 1, PerPage: 10})
	if err != nil {
		t.Fatal(err)
	}
	next := map[string]map[int]int{"library": {}, "history": {}}
	for _, it := range page.Items {
		next["library"][it.ID] = deref(it.NextEpisode)
	}
	for _, it := range history.Items {
		next["history"][it.AnimeID] = deref(it.NextEpisode)
	}
	for where, got := range next {
		if len(got) != 2 || got[1] != 6 {
			t.Errorf("%s says the next episode is %v, want 6 still to come for show 1", where, got)
		}
		if got[2] != 0 {
			t.Errorf("%s holds back episode 6 of show 2, which is on the PC", where)
		}
	}
}

func delayedShow(t *testing.T, progress int) *Store {
	t.Helper()
	s := newTestStore(t)
	ctx := context.Background()
	seedCatalogue(t, s, 1, "RELEASING", 12)
	soon := time.Now().Add(24 * time.Hour).Unix()
	if _, err := s.w.ExecContext(ctx, `UPDATE anime SET next_episode = 5, next_airing_at = ? WHERE id = 1`, soon); err != nil {
		t.Fatal(err)
	}
	var eps []metadata.Episode
	for n := 1; n <= 6; n++ {
		eps = append(eps, metadata.Episode{Number: n, TitleEN: "Title"})
	}
	if _, err := s.SaveEpisodes(ctx, 1, eps); err != nil {
		t.Fatal(err)
	}
	watchingAt(t, s, "CURRENT", progress, 1000)
	if _, err := s.w.ExecContext(ctx, `UPDATE anime SET next_episode = NULL, next_airing_at = NULL WHERE id = 1`); err != nil {
		t.Fatal(err)
	}
	return s
}

func TestAnEpisodeWithoutADateIsNotOffered(t *testing.T) {
	s := delayedShow(t, 4)
	ctx := context.Background()

	if aired, _ := s.EpisodeAired(ctx, 1, 5); aired {
		t.Error("episode 5 counts as out")
	}
	if aired, _ := s.EpisodeAired(ctx, 1, 4); !aired {
		t.Error("episode 4 is out")
	}
	if next, err := s.NextEpisode(ctx, 1, 4); err != nil || next != 0 {
		t.Errorf("next = %d, %v, want none", next, err)
	}
	if got := resumeKey(t, s); got != "" {
		t.Errorf("Home still offers it: %q", got)
	}
	eps, err := s.Episodes(ctx, 1)
	if err != nil || len(eps) != 4 {
		t.Errorf("%d episodes listed, %v, want the 4 that are out", len(eps), err)
	}
}

func TestAFoundCopyOfAnUndatedEpisodeIsOffered(t *testing.T) {
	s := delayedShow(t, 4)
	ctx := context.Background()
	if _, err := s.w.ExecContext(ctx, `
		INSERT INTO notified_release (info_hash, anime_id, episode, created_at) VALUES ('abc', 1, 5, 1)`); err != nil {
		t.Fatal(err)
	}
	if aired, _ := s.EpisodeAired(ctx, 1, 5); !aired {
		t.Error("a release exists, so episode 5 is out")
	}
	if next, _ := s.NextEpisode(ctx, 1, 4); next != 5 {
		t.Errorf("next = %d, want 5", next)
	}
	if got := resumeKey(t, s); got != "next" {
		t.Errorf("Home does not offer it: %q", got)
	}
}

func TestADelayEndsWhenTheDateComesBack(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedCatalogue(t, s, 1, "RELEASING", 12)
	was := time.Now().Add(24 * time.Hour).Unix()
	set := func(at int64) {
		t.Helper()
		if _, err := s.w.ExecContext(ctx, `UPDATE anime SET next_episode = 5, next_airing_at = ? WHERE id = 1`, at); err != nil {
			t.Fatal(err)
		}
	}
	set(was)
	set(was + 7*86400)
	if _, ok := s.ShowDelay(ctx, 1); !ok {
		t.Fatal("a week later is a delay")
	}
	set(was + 3600)
	if d, ok := s.ShowDelay(ctx, 1); ok {
		t.Errorf("still delayed: %+v", d)
	}
}

func TestAHiatusIsCheckedOnceADay(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	now := time.Now()
	for id, synced := range map[int]time.Time{1: now.Add(-25 * time.Hour), 2: now.Add(-7 * time.Hour), 3: now.Add(-25 * time.Hour)} {
		seedCatalogue(t, s, id, "HIATUS", 12)
		if _, err := s.w.ExecContext(ctx, `UPDATE anime SET synced_at = ? WHERE id = ?`, synced.Unix(), id); err != nil {
			t.Fatal(err)
		}
	}
	for _, id := range []int{1, 2} {
		if err := s.SetFollow(ctx, id, true); err != nil {
			t.Fatal(err)
		}
	}
	ids, err := s.StaleAiring(ctx, now, 10)
	if err != nil || len(ids) != 1 || ids[0] != 1 {
		t.Errorf("due = %v, %v, want only the followed show checked yesterday", ids, err)
	}
}
