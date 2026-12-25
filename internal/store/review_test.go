package store

import (
	"context"
	"testing"
	"time"
)

func TestAStaleEpisodeListIsNoBreak(t *testing.T) {
	ctx := context.Background()
	for _, c := range []struct {
		name string
		read time.Duration
		next int
	}{
		{"read just after episode 12", 29 * 24 * time.Hour, 13},
		{"read today", time.Hour, 0},
	} {
		s := breakShow(t, 30*24*time.Hour, 12)
		if _, err := s.w.Exec(`INSERT OR REPLACE INTO corpus_source (name, refreshed_at, records) VALUES (?, ?, 12)`,
			episodesKey(1), time.Now().Add(-c.read).Unix()); err != nil {
			t.Fatal(err)
		}
		if next, _ := s.NextEpisode(ctx, 1, 12); next != c.next {
			t.Errorf("%s: next = %d, want %d", c.name, next, c.next)
		}
	}
}

func TestADetachedFileStaysDetachedWhenItMoves(t *testing.T) {
	ctx := context.Background()
	s := newTestStore(t)
	seedAnime(t, s, 1)
	move := func(stamp int64, path string) {
		t.Helper()
		if _, err := s.SaveLocalFiles(ctx, stamp, []LocalFile{{Path: path, Size: 100, Modified: 5, Confidence: 0.4}}); err != nil {
			t.Fatal(err)
		}
		if _, err := s.SweepLocal(ctx, stamp, []string{`C:\a`, `C:\b`, `C:\c`}); err != nil {
			t.Fatal(err)
		}
	}
	set := func(query string) {
		t.Helper()
		if _, err := s.w.Exec(query); err != nil {
			t.Fatal(err)
		}
	}
	move(1, `C:\a\1.mkv`)
	set(`UPDATE local_file SET anime_id = 1, episode = 7, confidence = 1`)
	move(2, `C:\b\1.mkv`)
	if n := count(t, s, `SELECT count(*) FROM local_file WHERE missing = 0 AND anime_id = 1`); n != 1 {
		t.Fatalf("the moved file lost its show")
	}
	set(`UPDATE local_file SET anime_id = NULL, episode = NULL, confidence = 1 WHERE missing = 0`)
	move(3, `C:\c\1.mkv`)
	if n := count(t, s, `SELECT count(*) FROM local_file WHERE missing = 0 AND anime_id = 1`); n != 0 {
		t.Error("the show the user took off came back")
	}
}
