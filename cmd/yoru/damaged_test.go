package main

import (
	"bytes"
	"context"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"yoru/internal/db"
	"yoru/internal/store"
)

func withName(t *testing.T, path, name string) {
	t.Helper()
	conn, err := openDatabase(path)
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	if err := store.New(conn).SetSetting(t.Context(), "marker", name); err != nil {
		t.Fatal(err)
	}
}

func nameIn(t *testing.T, conn *db.DB) string {
	t.Helper()
	name, err := store.New(conn).Setting(t.Context(), "marker")
	if err != nil {
		t.Fatal(err)
	}
	return name
}

func TestADamagedDatabaseOffersTheLastGoodCopy(t *testing.T) {
	broken := bytes.Repeat([]byte("scrambled "), 900)
	at := time.Date(2026, 12, 20, 21, 30, 0, 0, time.Local)
	for name, tc := range map[string]struct {
		copy, yes, asked bool
		words, alone     string
	}{
		"a copy is taken":      {copy: true, yes: true, asked: true, words: "20 December 2026, 21:30"},
		"a copy is refused":    {copy: true, asked: true, words: "20 December 2026, 21:30"},
		"nobody can be asked":  {copy: true, words: "last good copy", alone: "yoru-backup-2026-12-20.db"},
		"an empty start":       {yes: true, asked: true, words: "no good copy"},
		"no empty start":       {asked: true, words: "no good copy"},
		"no copy and no asker": {words: "no good copy", alone: "no good copy"},
	} {
		t.Run(name, func(t *testing.T) {
			dir, downloads := t.TempDir(), t.TempDir()
			live := filepath.Join(dir, "yoru.db")
			if err := os.WriteFile(live, broken, 0o600); err != nil {
				t.Fatal(err)
			}
			saved := filepath.Join(downloads, "yoru-backup-2026-12-20.db")
			if tc.copy {
				withName(t, saved, "saved")
				if err := os.Chtimes(saved, at, at); err != nil {
					t.Fatal(err)
				}
			}
			told := ""
			data, err := openOrRecover(t.Context(), live, downloads, func(_ context.Context, _, text, _, _ string) (bool, bool) {
				told = text
				return tc.yes, tc.asked
			}, quiet())
			if !strings.Contains(told, tc.words) || !strings.Contains(told, dir) || strings.Contains(told, "malformed") {
				t.Errorf("asked %q, want %q and the folder", told, tc.words)
			}
			if !tc.yes {
				if err == nil {
					t.Fatal("Yoru went on without an answer")
				}
				if tc.asked != errors.Is(err, errLeftDamaged) || !strings.Contains(err.Error(), tc.alone) {
					t.Errorf("ended with %q", err)
				}
				if got, _ := os.ReadFile(live); !bytes.Equal(got, broken) {
					t.Error("the damaged database was changed")
				}
				if kept, _ := filepath.Glob(live + ".damaged-*"); len(kept) != 0 {
					t.Errorf("moved without a yes: %v", kept)
				}
				return
			}
			if err != nil {
				t.Fatal(err)
			}
			defer data.conn.Close()
			want := ""
			if tc.copy {
				want = "saved"
			}
			if got := nameIn(t, data.conn); got != want || data.copied != tc.copy || data.anew == tc.copy {
				t.Errorf("opened %q, copied %v, empty %v", got, data.copied, data.anew)
			}
			kept, _ := filepath.Glob(live + ".damaged-*")
			if len(kept) != 1 {
				t.Fatalf("kept %v, want the damaged database", kept)
			}
			if got, _ := os.ReadFile(kept[0]); !bytes.Equal(got, broken) {
				t.Error("the damaged database was not kept as it was")
			}
			if _, err := os.Stat(saved); tc.copy && err != nil {
				t.Errorf("the backup file was taken away: %v", err)
			}
		})
	}
}

func TestAWholeDatabaseNeverAsks(t *testing.T) {
	live := filepath.Join(t.TempDir(), "yoru.db")
	never := func(context.Context, string, string, string, string) (bool, bool) {
		t.Error("asked about a whole database")
		return true, true
	}
	for range 2 {
		data, err := openOrRecover(t.Context(), live, "", never, quiet())
		if err != nil || data.copied || data.anew {
			t.Fatalf("copied %v, empty %v, %v", data.copied, data.anew, err)
		}
		data.conn.Close()
	}
	conn, err := openDatabase(live)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := conn.W.Exec(`DROP TABLE setting`); err != nil {
		t.Fatal(err)
	}
	conn.Close()
	if _, err := openOrRecover(t.Context(), live, "", never, quiet()); err == nil {
		t.Error("a start without settings went through")
	}
}
