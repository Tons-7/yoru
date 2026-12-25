package store

import (
	"context"
	"path/filepath"
	"testing"
	"time"

	"yoru/internal/db"
)

func TestACopyOfTheDatabaseDoesNotWaitForAWriter(t *testing.T) {
	s := newTestStore(t)
	seedAnime(t, s, 1)
	tx, err := s.w.Begin()
	if err != nil {
		t.Fatal(err)
	}
	defer tx.Rollback()
	if _, err := tx.Exec(`UPDATE anime SET title_romaji = 'Half done'`); err != nil {
		t.Fatal(err)
	}
	ctx, cancel := context.WithTimeout(context.Background(), 4*time.Second)
	defer cancel()
	path := filepath.Join(t.TempDir(), "copy.db")
	if err := s.SnapshotTo(ctx, path); err != nil {
		t.Fatalf("the copy waits for the write in progress: %v", err)
	}
	copied, err := db.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer copied.Close()
	var title string
	if err := copied.R.QueryRow(`SELECT title_romaji FROM anime`).Scan(&title); err != nil || title != "Show" {
		t.Errorf("the copy holds %q, %v", title, err)
	}
}
