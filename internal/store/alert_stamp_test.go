package store

import (
	"context"
	"testing"
)

func TestTheAlertsStampMovesWithEachSwitch(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedShow(t, s, 7, 12)
	was := s.AlertsStamp(ctx)
	if was == "" {
		t.Fatal("no stamp without any alert")
	}
	step := func(what string, moves bool, err error) {
		t.Helper()
		if err != nil {
			t.Fatal(err)
		}
		next := s.AlertsStamp(ctx)
		if (next != was) != moves {
			t.Errorf("%s: %q → %q, want it to move: %v", what, was, next, moves)
		}
		was = next
	}
	step("nothing", false, nil)
	step("alert on", true, s.SetNotify(ctx, 7, true))
	step("alert off", true, s.SetNotify(ctx, 7, false))
	step("auto-download on", true, s.SetAnimePref(ctx, 7, "autodownload.enabled", "true"))
	step("auto-download off", true, s.SetAnimePref(ctx, 7, "autodownload.enabled", "false"))
	_, err := s.MarkWatched(ctx, 7, 1)
	step("an episode watched", false, err)
}

func TestTheReadyStampMovesWhenAnEpisodeIsPicked(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedShow(t, s, 7, 12)
	exec := func(query string) {
		t.Helper()
		if _, err := s.w.ExecContext(ctx, query); err != nil {
			t.Fatal(err)
		}
	}
	exec(`INSERT INTO torrent (info_hash, name, added_at) VALUES ('a', 'pack', 1)`)
	exec(`INSERT INTO torrent_file (info_hash, file_index, path, size_bytes, anime_id, ep_key, selected) VALUES ('a', 0, '1.mkv', 100, 7, '1', 0)`)
	before := s.ReadyStamp(ctx)
	if before == "" {
		t.Fatal("no stamp")
	}
	exec(`UPDATE torrent_file SET selected = 1`)
	if s.ReadyStamp(ctx) == before {
		t.Error("a picked episode did not move the stamp, so Schedule keeps saying Not found yet")
	}
}
