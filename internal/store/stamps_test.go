package store

import (
	"context"
	"testing"
)

func TestTheStampsMoveOnlyWhenSomethingChanged(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	exec := func(query string, args ...any) {
		t.Helper()
		if _, err := s.w.ExecContext(ctx, query, args...); err != nil {
			t.Fatal(err)
		}
	}
	exec(`INSERT INTO anime (id, title_romaji, synced_at) VALUES (7, 'Show', 1)`)
	exec(`INSERT INTO episode (anime_id, ep_key, number) VALUES (7, '1', 1)`)

	list, files := s.ListStamp(ctx), s.FilesStamp(ctx)
	if list == "" || files == "" {
		t.Fatalf("stamps %q and %q, want both set on an empty list", list, files)
	}
	step := func(what string, listMoves, filesMove bool) {
		t.Helper()
		nextList, nextFiles := s.ListStamp(ctx), s.FilesStamp(ctx)
		if (nextList != list) != listMoves {
			t.Errorf("%s: list stamp %q → %q, want it to move: %v", what, list, nextList, listMoves)
		}
		if (nextFiles != files) != filesMove {
			t.Errorf("%s: files stamp %q → %q, want it to move: %v", what, files, nextFiles, filesMove)
		}
		list, files = nextList, nextFiles
	}

	step("nothing", false, false)
	exec(`INSERT INTO list_entry (id, anime_id, status, local_updated_at) VALUES (1, 7, 'CURRENT', 100)`)
	step("a show listed", true, false)
	exec(`UPDATE list_entry SET score = 80`)
	step("a score in the same second", true, false)
	exec(`INSERT INTO anime (id, title_romaji, synced_at) VALUES (8, 'Other', 1)`)
	exec(`INSERT INTO list_entry (id, anime_id, status, remote_updated_at, local_updated_at) VALUES (2, 8, 'CURRENT', 10, 10)`)
	exec(`UPDATE list_entry SET remote_updated_at = 100 WHERE id = 1`)
	step("a second show", true, false)
	exec(`UPDATE list_entry SET status = 'PAUSED', remote_updated_at = 50, local_updated_at = 50 WHERE id = 2`)
	step("a status changed on the site before the last change here", true, false)
	exec(`INSERT INTO playback (anime_id, ep_key, position_s, last_played_at) VALUES (7, '1', 30, 100)`)
	exec(`UPDATE playback SET position_s = 60, last_played_at = 130`)
	step("an episode being watched", false, false)
	exec(`UPDATE playback SET watched = 1`)
	step("an episode watched", true, false)
	exec(`INSERT INTO user_anime (anime_id, favourite, updated_at) VALUES (7, 1, 140)`)
	step("a favourite", true, false)
	exec(`INSERT INTO local_file (path, size, modified, scanned_at) VALUES ('a.mkv', 1, 1, 1)`)
	step("a new file", false, true)
	exec(`UPDATE local_file SET scanned_at = 2`)
	step("a scan that found nothing new", false, false)
	exec(`UPDATE local_file SET anime_id = 7, episode = 1`)
	step("a file given its episode", false, true)
	exec(`UPDATE local_file SET missing = 1`)
	step("a file gone", false, true)
}
