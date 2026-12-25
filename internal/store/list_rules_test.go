package store

import (
	"errors"
	"fmt"
	"slices"
	"testing"
	"time"
)

func count(t *testing.T, s *Store, query string, args ...any) int {
	t.Helper()
	var n int
	if err := s.r.QueryRowContext(t.Context(), query, args...).Scan(&n); err != nil {
		t.Fatal(err)
	}
	return n
}

func TestRemovingAListEntryUnfollowsIt(t *testing.T) {
	s := newTestStore(t)
	ctx := t.Context()
	current := "CURRENT"
	upNextShows(t, s, Entry{ID: 10, AnimeID: 1, Status: &current, Progress: 3, UpdatedAt: 100},
		Entry{ID: 11, AnimeID: 2, Status: &current, Progress: 1, UpdatedAt: 100})
	for _, id := range []int{1, 2} {
		s.MarkPushed(ctx, "mal", id, 3, "CURRENT", 0, 0)
		s.SetFollow(ctx, id, true)
	}
	if err := s.RemoveListEntry(ctx, 1); err != nil {
		t.Fatal(err)
	}
	for id, want := range map[int]int{1: 0, 2: 1} {
		if n := count(t, s, `SELECT count(*) FROM list_entry WHERE anime_id = ?`, id); n != want {
			t.Errorf("show %d: %d list entries, want %d", id, n, want)
		}
		if n := count(t, s, `SELECT count(DISTINCT anime_id) FROM tracker_push WHERE anime_id = ?`, id); n != want {
			t.Errorf("show %d: %d push records, want %d", id, n, want)
		}
		if on, _ := s.FollowsOf(ctx, []int{id}); on[id] != (want == 1) {
			t.Errorf("show %d: followed %v", id, on[id])
		}
	}
}

func TestForgetPushedTouchesOneTracker(t *testing.T) {
	s := newTestStore(t)
	ctx := t.Context()
	upNextShows(t, s)
	for _, tracker := range []string{"mal", "anilist"} {
		s.MarkPushed(ctx, tracker, 1, 3, "CURRENT", 0, 0)
		s.Pulled(ctx, tracker)
	}
	if err := s.ForgetPushed(ctx, "mal"); err != nil {
		t.Fatal(err)
	}
	for tracker, want := range map[string]int{"mal": 0, "anilist": 1} {
		if n := count(t, s, `SELECT count(*) FROM tracker_push WHERE tracker = ?`, tracker); n != want {
			t.Errorf("%s: %d push records, want %d", tracker, n, want)
		}
		if at, _ := s.Setting(ctx, tracker+".pulled_at"); (at != "") != (want == 1) {
			t.Errorf("%s: pulled_at %q", tracker, at)
		}
	}
}

func TestLatestEpisodeOfAFollowedShow(t *testing.T) {
	now := time.Date(2026, 6, 15, 12, 0, 0, 0, time.UTC)
	day := func(ago int) string { return now.AddDate(0, 0, -ago).Format("2006-01-02") }
	for _, c := range []struct {
		name string
		f    Follow
		want int
	}{
		{"next has aired", Follow{NextEpisode: 5, NextAiringAt: now.Unix() - 1}, 5},
		{"next is still to come", Follow{NextEpisode: 5, NextAiringAt: now.Unix() + 60}, 4},
		{"next without a time", Follow{NextEpisode: 5}, 4},
		{"ended this week", Follow{Episodes: 12, EndDate: day(6)}, 12},
		{"ends today", Follow{Episodes: 12, EndDate: day(0)}, 12},
		{"ended before that", Follow{Episodes: 12, EndDate: day(8)}, 0},
		{"ends next week", Follow{Episodes: 12, EndDate: day(-7)}, 0},
		{"nothing known", Follow{Episodes: 12}, 0},
	} {
		if got := c.f.Latest(now.Unix()); got != c.want {
			t.Errorf("%s: %d, want %d", c.name, got, c.want)
		}
	}
}

func TestUpNextSkipsWhatHasNotAired(t *testing.T) {
	s := newTestStore(t)
	ctx := t.Context()
	upNextShows(t, s)
	s.w.ExecContext(ctx, `UPDATE anime SET status = 'RELEASING', next_episode = 4, next_airing_at = ? WHERE id = 2`, time.Now().Add(time.Hour).Unix())
	for _, p := range []Pick{{1, 1}, {2, 3}, {2, 4}, {3, 1}} {
		if ok, err := s.AddUpNext(ctx, p.AnimeID, p.Episode); !ok || err != nil {
			t.Fatalf("add %v: %v %v", p, ok, err)
		}
	}
	items, err := s.UpNextAfter(ctx, 1, 1)
	if err != nil {
		t.Fatal(err)
	}
	var got []string
	for _, it := range items {
		got = append(got, fmt.Sprintf("%d:%d", it.AnimeID, it.Episode))
	}
	if !slices.Equal(got, []string{"2:3", "3:1"}) {
		t.Fatalf("after 1:1 comes %v, want 2:3 then 3:1", got)
	}
}

func TestDownloadNowIgnoresTheRetryTime(t *testing.T) {
	s := newTestStore(t)
	ctx := t.Context()
	upNextShows(t, s)
	s.Enqueue(ctx, 1, 0, []int{1})
	if _, ok, _ := s.NextQueued(ctx); !ok {
		t.Fatal("nothing queued")
	}
	if err := s.Defer(ctx, 1, "1", errors.New("no peers"), time.Now().Add(time.Hour)); err != nil {
		t.Fatal(err)
	}
	if _, ok, _ := s.NextQueued(ctx); ok {
		t.Fatal("a deferred episode started before its time")
	}
	q, ok, err := s.ClaimQueued(ctx, 1, "1")
	if err != nil || !ok || q.Episode != 1 || q.Attempts != 1 {
		t.Fatalf("claimed %+v, %v, %v", q, ok, err)
	}
	if _, ok, _ := s.ClaimQueued(ctx, 1, "1"); ok {
		t.Fatal("claimed twice")
	}
}

func TestMovingInLineNeverPutsRowsAheadOfNow(t *testing.T) {
	s := newTestStore(t)
	ctx := t.Context()
	upNextShows(t, s)
	s.Enqueue(ctx, 1, 0, []int{1, 2, 3, 4, 5, 6})
	if ok, err := s.MoveQueued(ctx, 1, "6", "top"); err != nil || !ok {
		t.Fatalf("moved %v, %v", ok, err)
	}
	if n := count(t, s, `SELECT count(*) FROM download_queue WHERE queued_at > ?`, time.Now().Unix()); n != 0 {
		t.Fatalf("%d rows are queued in the future, so a new one would land among them", n)
	}
	s.Enqueue(ctx, 2, 0, []int{1})
	var last int
	s.r.QueryRowContext(ctx, `SELECT anime_id FROM download_queue ORDER BY queued_at DESC, anime_id DESC LIMIT 1`).Scan(&last)
	if last != 2 {
		t.Fatalf("the newest row is not last (show %d is)", last)
	}
}

func TestMarkSyncedLeavesShowsThatAiredSince(t *testing.T) {
	s := newTestStore(t)
	ctx := t.Context()
	upNextShows(t, s)
	now := time.Now()
	s.w.ExecContext(ctx, `UPDATE anime SET synced_at = 1000`)
	s.w.ExecContext(ctx, `UPDATE anime SET next_airing_at = ? WHERE id = 2`, now.Add(-time.Minute).Unix())
	s.w.ExecContext(ctx, `UPDATE anime SET next_airing_at = ? WHERE id = 3`, now.Add(time.Hour).Unix())
	if err := s.MarkSynced(ctx, []int{1, 2, 3}, now); err != nil {
		t.Fatal(err)
	}
	for id, moved := range map[int]bool{1: true, 2: false, 3: true} {
		if at := count(t, s, `SELECT synced_at FROM anime WHERE id = ?`, id); (at == int(now.Unix())) != moved {
			t.Errorf("show %d: synced_at %d, want it moved: %v", id, at, moved)
		}
	}
	if err := s.MarkSynced(ctx, nil, now); err != nil {
		t.Error(err)
	}
}

func TestDeadAnimeInOneAsk(t *testing.T) {
	s := newTestStore(t)
	ctx := t.Context()
	var ids []int
	for i := 1; i <= 900; i++ {
		ids = append(ids, i)
	}
	if err := s.MarkDead(ctx, []int{3, 450, 899}); err != nil {
		t.Fatal(err)
	}
	dead, err := s.DeadAnime(ctx, ids)
	if err != nil || len(dead) != 3 || !dead[3] || !dead[450] || !dead[899] {
		t.Fatalf("dead = %v, %v", dead, err)
	}
	if none, err := s.DeadAnime(ctx, nil); err != nil || len(none) != 0 {
		t.Fatalf("asked about nothing: %v, %v", none, err)
	}
}

func TestLosingEveryLinkRegroupsTheOthers(t *testing.T) {
	s := newTestStore(t)
	ctx := t.Context()
	for i, id := range []int{80, 81, 82} {
		seedCatalogue(t, s, id, "FINISHED", 12)
		s.w.ExecContext(ctx, `UPDATE anime SET start_date = ? WHERE id = ?`, fmt.Sprintf("20%d-01-01", 10+i), id)
	}
	if err := s.SaveRelations(ctx, nil, []Relation{{AnimeID: 80, RelatedID: 81, Kind: "SEQUEL"}, {AnimeID: 81, RelatedID: 82, Kind: "SEQUEL"}}); err != nil {
		t.Fatal(err)
	}
	if _, err := s.RebuildFranchisesFor(ctx, nil, nil); err != nil {
		t.Fatal(err)
	}
	if err := s.SaveRelations(ctx, []int{81}, nil); err != nil {
		t.Fatal(err)
	}
	s.w.ExecContext(ctx, `DELETE FROM relation`)
	if _, err := s.RebuildFranchisesFor(ctx, []int{81}, nil); err != nil {
		t.Fatal(err)
	}
	if n := count(t, s, `SELECT count(*) FROM franchise`); n != 0 {
		t.Fatalf("%d rows still group shows that are no longer linked", n)
	}
}

func TestPausingARelease(t *testing.T) {
	s := newTestStore(t)
	ctx := t.Context()
	upNextShows(t, s)
	for i, ep := range []string{"1", "2", "3"} {
		if err := s.RecordTorrent(ctx, TorrentRecord{InfoHash: "PACK", EngineID: 1, Name: "pack", AnimeID: 1, EpKey: ep, FileIndex: i, FilePath: ep + ".mkv", TotalSize: 10}); err != nil {
			t.Fatal(err)
		}
	}
	s.w.ExecContext(ctx, `UPDATE cache_entry SET complete = 1 WHERE file_index = 2`)
	s.Enqueue(ctx, 1, 0, []int{1, 2, 3})

	refs, err := s.ReleaseEpisodes(ctx, "pack", -1)
	if err != nil || len(refs) != 3 || refs[0].EpKey != "1" || refs[2].EpKey != "3" {
		t.Fatalf("episodes %v, %v", refs, err)
	}
	if one, _ := s.ReleaseEpisodes(ctx, "pack", 1); len(one) != 1 || one[0].EpKey != "2" {
		t.Fatalf("one file: %v", one)
	}
	paused := func() int { return count(t, s, `SELECT count(*) FROM download_queue WHERE state = 'paused'`) }
	if n, err := s.SetReleaseQueuedPaused(ctx, "pack", -1, true); err != nil || n != 2 || paused() != 2 {
		t.Fatalf("paused %d (%d in the queue), %v; want the two unfinished episodes", n, paused(), err)
	}
	if n, err := s.SetReleaseQueuedPaused(ctx, "pack", -1, false); err != nil || n != 2 || paused() != 0 {
		t.Fatalf("resumed %d (%d still paused), %v", n, paused(), err)
	}
}
