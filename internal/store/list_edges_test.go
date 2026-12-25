package store

import (
	"context"
	"path/filepath"
	"slices"
	"testing"
	"time"
)

func TestClearingHistoryKeepsWhatWasPutAway(t *testing.T) {
	ctx := context.Background()
	for _, scope := range []struct {
		animeID int
		epKey   string
	}{{0, ""}, {1, ""}, {1, "3"}} {
		s := newTestStore(t)
		seedCatalogue(t, s, 1, "FINISHED", 12)
		watchingAt(t, s, "CURRENT", 2, 1000)
		playThrough(t, s, 1, "3", 0, 300, 1400)
		if err := s.DismissResume(ctx, 1, "3"); err != nil {
			t.Fatal(err)
		}
		if got := resumeKey(t, s); got != "" {
			t.Fatalf("a show taken off Continue watching still offers %q", got)
		}
		if n, err := s.ForgetHistory(ctx, scope.animeID, scope.epKey); err != nil || n != 1 {
			t.Fatalf("%+v: forgot %d, %v", scope, n, err)
		}
		if got := resumeKey(t, s); got != "" {
			t.Errorf("%+v: the show came back to Continue watching", scope)
		}
		if page, _ := s.History(ctx, Paging{Page: 1, PerPage: 10}); len(page.Items) != 0 {
			t.Errorf("%+v: %d entries left in the history", scope, len(page.Items))
		}
		if n := count(t, s, `SELECT count(*) FROM playback WHERE position_s > 0 OR last_played_at > 0 OR play_count > 0`); n != 0 {
			t.Errorf("%+v: the position is still kept", scope)
		}
		if n, err := s.ForgetHistory(ctx, scope.animeID, scope.epKey); err != nil || n != 0 {
			t.Errorf("%+v: a second clear says %d, %v", scope, n, err)
		}
	}
}

func TestNewEpisodesFirst(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	for id := 1; id <= 6; id++ {
		seedCatalogue(t, s, id, "RELEASING", 12)
		if _, err := s.w.Exec(`INSERT INTO list_entry (id, anime_id, status, progress, local_updated_at) VALUES (?1, ?1, 'CURRENT', 4, ?2)`,
			id, 100-id); err != nil {
			t.Fatal(err)
		}
	}
	ended := time.Now().UTC().AddDate(0, 0, -1).Format("2006-01-02")
	if _, err := s.w.Exec(`
		UPDATE anime SET next_episode = 5, next_airing_at = unixepoch() + 86400 WHERE id = 1;
		UPDATE anime SET next_episode = NULL WHERE id = 2;
		UPDATE anime SET status = 'FINISHED', end_date = '2001-01-01' WHERE id = 3;
		UPDATE anime SET next_episode = 5, next_airing_at = unixepoch() - 3600 WHERE id = 4;
		UPDATE anime SET status = 'FINISHED', end_date = ?1, episode_count = 5 WHERE id = 5;
		UPDATE anime SET next_episode = 6, next_airing_at = unixepoch() + 86400 WHERE id = 6`, ended); err != nil {
		t.Fatal(err)
	}
	page, err := s.Library(ctx, LibraryFilter{Sort: "new"}, Paging{Page: 1, PerPage: 10})
	if err != nil {
		t.Fatal(err)
	}
	first := libraryIDs(page)[:3]
	slices.Sort(first)
	if !slices.Equal(first, []int{4, 5, 6}) {
		t.Errorf("first come %v, want the just aired 4, the finale of 5 and 6", first)
	}
}

func TestAShowWithEpisodesPastItsCountIsNotCompleted(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	for next, want := range map[int]string{13: "CURRENT", 12: "COMPLETED"} {
		if _, err := s.w.Exec(`DELETE FROM anime`); err != nil {
			t.Fatal(err)
		}
		seedCatalogue(t, s, 1, "RELEASING", 12)
		if _, err := s.w.Exec(`UPDATE anime SET next_episode = ?, next_airing_at = unixepoch() + 86400`, next); err != nil {
			t.Fatal(err)
		}
		if _, err := s.MarkWatched(ctx, 1, 12); err != nil {
			t.Fatal(err)
		}
		if got := entryOf(t, s, 1).Status; got != want {
			t.Errorf("episode %d next: watching 12 of 12 makes it %s, want %s", next, got, want)
		}
	}
}

func TestAScoreClearedOnOneSiteIsClearedOnTheOther(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedCatalogue(t, s, 1, "RELEASING", 12)
	watchingAt(t, s, "CURRENT", 4, 1000)
	if err := s.SetScore(ctx, 1, 80); err != nil {
		t.Fatal(err)
	}
	for _, c := range []struct {
		score int
		want  bool
	}{{70, false}, {0, true}, {0, true}, {60, false}, {0, true}} {
		if ok, err := s.ApplyRemote(ctx, RemoteEntry{AnimeID: 1, Status: "CURRENT", Progress: 4, Score: c.score,
			Since: time.Now().Add(time.Hour).Unix()}); err != nil || !ok {
			t.Fatalf("apply: %v %v", ok, err)
		}
		if got := entryOf(t, s, 1); got.ScoreCleared != c.want || got.Score != c.score {
			t.Errorf("score %d from the site: kept %d, cleared %v, want %v", c.score, got.Score, got.ScoreCleared, c.want)
		}
	}
}

func TestARewatchCancelledAtOnceIsNotCounted(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedCatalogue(t, s, 1, "FINISHED", 12)
	watchingAt(t, s, "CURRENT", 11, 1000)
	watch(t, s, 1, 12)
	repeat := func(watched int) int {
		for _, status := range []string{StatusRepeating, "COMPLETED"} {
			if err := s.SetListStatus(ctx, 1, status, -1); err != nil {
				t.Fatal(err)
			}
			if status == StatusRepeating && watched > 0 {
				watch(t, s, 1, watched)
			}
		}
		got := entryOf(t, s, 1)
		if got.Status != "COMPLETED" || got.Progress != 12 || got.CompletedAt == "" {
			t.Errorf("back at completed the entry is %+v", got)
		}
		return got.Repeat
	}
	if n := repeat(0); n != 0 {
		t.Errorf("a rewatch cancelled at once counts as %d", n)
	}
	if err := s.SetListStatus(ctx, 1, StatusCurrent, -1); err != nil {
		t.Fatal(err)
	}
	if got := entryOf(t, s, 1); got.Progress != 12 || got.CompletedAt == "" {
		t.Errorf("after a cancelled rewatch, Watching gives %+v", got)
	}
	if err := s.SetListStatus(ctx, 1, "COMPLETED", -1); err != nil {
		t.Fatal(err)
	}
	if n := repeat(3); n != 1 {
		t.Errorf("a rewatch ended after three episodes counts as %d, want 1", n)
	}
}

func TestAMovedFileKeepsTheShowChosenByHand(t *testing.T) {
	ctx := context.Background()
	for _, outside := range []bool{false, true} {
		s := newTestStore(t)
		seedAnime(t, s, 1)
		save := func(stamp int64, f LocalFile) {
			if _, err := s.SaveLocalFiles(ctx, stamp, []LocalFile{f}); err != nil {
				t.Fatal(err)
			}
		}
		save(1, LocalFile{Path: `C:\old\a.mkv`, Size: 100, Modified: 5})
		save(1, LocalFile{Path: `C:\old\b.mkv`, Size: 200, Modified: 5})
		if _, err := s.w.Exec(`UPDATE local_file SET anime_id = 1, episode = 7, season = 1, confidence = 1 WHERE size = 100`); err != nil {
			t.Fatal(err)
		}
		save(2, LocalFile{Path: `C:\new\a.mkv`, Size: 100, Modified: 5, Confidence: 0.4})
		save(2, LocalFile{Path: `C:\new\b.mkv`, Size: 200, Modified: 5})
		save(2, LocalFile{Path: `C:\new\c.mkv`, Size: 100, Modified: 6})
		var err error
		if outside {
			_, err = s.SweepOutside(ctx, []string{`C:\new`})
		} else {
			_, err = s.SweepLocal(ctx, 2, []string{`C:\old`, `C:\new`})
		}
		if err != nil {
			t.Fatal(err)
		}
		if n := count(t, s, `SELECT count(*) FROM local_file WHERE missing = 0 AND anime_id = 1 AND episode = 7 AND confidence = 1`); n != 1 {
			t.Errorf("outside %v: %d files on the chosen show, want the moved one", outside, n)
		}
		if n := count(t, s, `SELECT count(*) FROM local_file WHERE missing = 0 AND anime_id = 1 AND path NOT LIKE '%new\a.mkv'`); n != 0 {
			t.Errorf("outside %v: another file took the show too", outside)
		}
	}
}

func TestOnlyTheRemovedFoldersFilesGo(t *testing.T) {
	s := newTestStore(t)
	ctx := t.Context()
	at := func(parts ...string) string { return filepath.Join(append([]string{t.TempDir()}, parts...)...) }
	gone, kept := at("Removed_1"), at("Kept")
	inner := filepath.Join(gone, "Linked")
	var files []LocalFile
	for i, dir := range []string{gone, gone + "0", inner, kept} {
		files = append(files, LocalFile{Path: filepath.Join(dir, "a.mkv"), Size: int64(i + 1)})
	}
	if _, err := s.SaveLocalFiles(ctx, 1, files); err != nil {
		t.Fatal(err)
	}
	if n, err := s.SweepRemoved(ctx, nil, []string{kept}); err != nil || n != 0 {
		t.Errorf("with nothing removed %d files went, %v", n, err)
	}
	if n, err := s.SweepRemoved(ctx, []string{gone}, []string{kept, inner}); err != nil || n != 1 {
		t.Errorf("%d files went, %v; want the one in the removed folder", n, err)
	}
	if s.HoldsLocal(ctx, files[0].Path) {
		t.Error("the removed folder's file is still listed")
	}
	for _, f := range files[1:] {
		if !s.HoldsLocal(ctx, f.Path) {
			t.Errorf("%s went too", f.Path)
		}
	}
}
