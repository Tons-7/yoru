package db

import (
	"errors"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
)

func TestPendingRestoreSwapsTheDatabaseAndKeepsTheOld(t *testing.T) {
	dir := t.TempDir()
	live := filepath.Join(dir, "yoru.db")
	backup := filepath.Join(dir, "backup.db")
	for _, p := range []string{live, backup} {
		d, err := Open(p)
		if err != nil {
			t.Fatal(err)
		}
		if err := d.Migrate(); err != nil {
			t.Fatal(err)
		}
		d.Close()
	}
	d, err := Open(backup)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := d.W.Exec(`INSERT INTO setting (key, value) VALUES ('marker', 'from-backup')`); err != nil {
		t.Fatal(err)
	}
	if _, err := d.W.Exec(`PRAGMA wal_checkpoint(TRUNCATE)`); err != nil {
		t.Fatal(err)
	}
	d.Close()

	if err := CheckBackup(backup); err != nil {
		t.Fatalf("a real database should pass: %v", err)
	}
	if err := os.Rename(backup, RestorePath(live)); err != nil {
		t.Fatal(err)
	}
	for _, side := range []string{"-wal", "-shm"} {
		os.Remove(backup + side)
	}
	restored, err := ApplyPendingRestore(live)
	if err != nil || !restored {
		t.Fatalf("restore = %v, %v", restored, err)
	}
	if copies := keptCopies(t, live); len(copies) != 1 {
		t.Errorf("the old database should be kept: %v", copies)
	}
	d, err = Open(live)
	if err != nil {
		t.Fatal(err)
	}
	defer d.Close()
	var v string
	if err := d.R.QueryRow(`SELECT value FROM setting WHERE key = 'marker'`).Scan(&v); err != nil || v != "from-backup" {
		t.Errorf("marker = %q, %v; want the backup's data", v, err)
	}
}

func TestABadPendingRestoreLeavesTheDatabaseAlone(t *testing.T) {
	live := filepath.Join(t.TempDir(), "yoru.db")
	if err := os.WriteFile(live, []byte("the user's history"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(RestorePath(live), []byte("not a database at all"), 0o600); err != nil {
		t.Fatal(err)
	}
	if restored, err := ApplyPendingRestore(live); err == nil || restored {
		t.Errorf("restore = %v, %v; want it refused", restored, err)
	}
	if got, _ := os.ReadFile(live); string(got) != "the user's history" {
		t.Errorf("the database now holds %q", got)
	}
	if _, err := os.Stat(RestorePath(live)); err == nil {
		t.Error("the refused backup is still waiting")
	}
	if copies := keptCopies(t, live); len(copies) != 0 {
		t.Errorf("copies made for a restore that never happened: %v", copies)
	}
}

func keptCopies(t *testing.T, live string) []string {
	t.Helper()
	all, err := filepath.Glob(live + ".before-restore*")
	if err != nil {
		t.Fatal(err)
	}
	return slices.DeleteFunc(all, func(p string) bool {
		return strings.HasSuffix(p, "-wal") || strings.HasSuffix(p, "-shm")
	})
}

func marked(t *testing.T, path, marker string) {
	t.Helper()
	d, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer d.Close()
	if err := d.Migrate(); err != nil {
		t.Fatal(err)
	}
	if _, err := d.W.Exec(`INSERT INTO setting (key, value) VALUES ('marker', ?)`, marker); err != nil {
		t.Fatal(err)
	}
}

func markerOf(t *testing.T, path string) string {
	t.Helper()
	d, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer d.Close()
	var v string
	d.R.QueryRow(`SELECT value FROM setting WHERE key = 'marker'`).Scan(&v)
	return v
}

func TestASecondRestoreKeepsTheFirstDatabase(t *testing.T) {
	live := filepath.Join(t.TempDir(), "yoru.db")
	marked(t, live, "mine")
	old := live + ".before-restore-20200101-120000"
	if err := os.WriteFile(old, []byte("years ago"), 0o600); err != nil {
		t.Fatal(err)
	}
	for _, name := range []string{"wrong", "right"} {
		marked(t, RestorePath(live), name)
		if ok, err := ApplyPendingRestore(live); err != nil || !ok {
			t.Fatalf("restore %s = %v, %v", name, ok, err)
		}
	}
	if got := markerOf(t, live); got != "right" {
		t.Errorf("the database holds %q", got)
	}
	held := map[string]bool{}
	for _, path := range keptCopies(t, live) {
		held[markerOf(t, path)] = true
	}
	if !held["mine"] || !held["wrong"] || len(held) != 2 {
		t.Errorf("copies hold %v, want the first database and the wrong backup, and none from years ago", held)
	}
}

func TestARestoreTakesUncheckedChangesAlong(t *testing.T) {
	dir := t.TempDir()
	live, running := filepath.Join(dir, "yoru.db"), filepath.Join(dir, "running.db")
	marked(t, running, "saved")
	d, err := Open(running)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := d.W.Exec(`UPDATE setting SET value = 'just before the power cut' WHERE key = 'marker'`); err != nil {
		t.Fatal(err)
	}
	for _, side := range []string{"", "-wal"} {
		raw, err := os.ReadFile(running + side)
		if err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(live+side, raw, 0o600); err != nil {
			t.Fatal(err)
		}
	}
	d.Close()
	marked(t, RestorePath(live), "backup")
	if ok, err := ApplyPendingRestore(live); err != nil || !ok {
		t.Fatalf("restore = %v, %v", ok, err)
	}
	copies := keptCopies(t, live)
	if len(copies) != 1 || markerOf(t, copies[0]) != "just before the power cut" {
		t.Errorf("the kept copy misses the last changes: %v", copies)
	}
	if got := markerOf(t, live); got != "backup" {
		t.Errorf("the database holds %q", got)
	}
}

func TestARestoreThatCannotBeSwappedInNeverComesBackLater(t *testing.T) {
	tries, real := renameTries, rename
	renameTries = 2
	t.Cleanup(func() { renameTries, rename = tries, real })
	for _, held := range []string{"", ".restore"} {
		live := filepath.Join(t.TempDir(), "yoru.db")
		marked(t, live, "mine")
		marked(t, RestorePath(live), "backup")
		rename = func(from, to string) error {
			if from == live+held && !strings.HasSuffix(to, "-failed") {
				return errors.New("another program has it open")
			}
			return real(from, to)
		}
		if ok, err := ApplyPendingRestore(live); err == nil || ok {
			t.Fatalf("restore = %v, %v; want it refused", ok, err)
		}
		rename = real
		if ok, err := ApplyPendingRestore(live); err != nil || ok {
			t.Fatalf("the next start = %v, %v; want no restore", ok, err)
		}
		if got := markerOf(t, live); got != "mine" {
			t.Errorf("the database holds %q, want the current one", got)
		}
		if _, err := os.Stat(RestorePath(live) + "-failed"); err != nil {
			t.Errorf("the backup was not set aside: %v", err)
		}
	}
}

func TestARestoreWaitsForAProgramThatLetsGo(t *testing.T) {
	real := rename
	t.Cleanup(func() { rename = real })
	live := filepath.Join(t.TempDir(), "yoru.db")
	marked(t, live, "mine")
	marked(t, RestorePath(live), "backup")
	busy := 2
	rename = func(from, to string) error {
		if from == live && busy > 0 {
			busy--
			return errors.New("being scanned")
		}
		return real(from, to)
	}
	if ok, err := ApplyPendingRestore(live); err != nil || !ok {
		t.Fatalf("restore = %v, %v", ok, err)
	}
	if got := markerOf(t, live); got != "backup" {
		t.Errorf("the database holds %q", got)
	}
}

func TestBackupsYoruCannotUseAreRefused(t *testing.T) {
	dir := t.TempDir()
	newer := filepath.Join(dir, "newer.db")
	marked(t, newer, "from the future")
	bare := filepath.Join(dir, "bare.db")
	for path, statement := range map[string]string{
		newer: `INSERT INTO goose_db_version (version_id, is_applied) VALUES (99999, 1)`,
		bare: `CREATE TABLE goose_db_version (id INTEGER PRIMARY KEY, version_id INTEGER, is_applied INTEGER);
			INSERT INTO goose_db_version (version_id, is_applied) VALUES (5, 1)`,
	} {
		d, err := Open(path)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := d.W.Exec(statement); err != nil {
			t.Fatal(err)
		}
		d.Close()
	}
	if err := CheckBackup(newer); err == nil || errors.Is(err, ErrNotBackup) {
		t.Errorf("a backup from a newer Yoru: %v", err)
	}
	if err := CheckBackup(bare); !errors.Is(err, ErrNotBackup) {
		t.Errorf("a database without a library: %v", err)
	}
	live := filepath.Join(dir, "yoru.db")
	marked(t, live, "mine")
	if err := os.Rename(newer, RestorePath(live)); err != nil {
		t.Fatal(err)
	}
	if ok, err := ApplyPendingRestore(live); err == nil || ok {
		t.Errorf("restore = %v, %v; want it refused", ok, err)
	}
	if got := markerOf(t, live); got != "mine" {
		t.Errorf("the database holds %q, want the current one", got)
	}
}

func TestBackupSubtitlesNeverReplaceTheOnesHere(t *testing.T) {
	root := t.TempDir()
	from, to := filepath.Join(root, "from"), filepath.Join(root, "to")
	for path, body := range map[string]string{
		filepath.Join(from, "1-1.json"):     "backup one",
		filepath.Join(from, "1-2.json"):     "backup two",
		filepath.Join(from, "1-3.json.tmp"): "half written",
		filepath.Join(to, "1-1.json"):       "newer one",
		filepath.Join(to, "9-9.json"):       "only here",
	} {
		os.MkdirAll(filepath.Dir(path), 0o755)
		if err := os.WriteFile(path, []byte(body), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	path := filepath.Join(root, "yoru.db")
	if err := PackSubtitles(path, from); err != nil {
		t.Fatal(err)
	}
	d, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer d.Close()
	if _, err := d.W.Exec(`INSERT INTO backup_subtitle (name, body) VALUES ('../1-4.json', 'outside')`); err != nil {
		t.Fatal(err)
	}
	if err := d.UnpackSubtitles(to); err != nil {
		t.Fatal(err)
	}
	for name, want := range map[string]string{"1-1.json": "newer one", "1-2.json": "backup two", "9-9.json": "only here"} {
		if got, _ := os.ReadFile(filepath.Join(to, name)); string(got) != want {
			t.Errorf("%s = %q, want %q", name, got, want)
		}
	}
	if files, _ := os.ReadDir(to); len(files) != 3 {
		t.Errorf("%d files, want 3", len(files))
	}
	if _, err := os.Stat(filepath.Join(root, "1-4.json")); err == nil {
		t.Error("a backup wrote outside the subtitles folder")
	}
	os.Remove(filepath.Join(to, "1-2.json"))
	if err := d.UnpackSubtitles(to); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(filepath.Join(to, "1-2.json")); err == nil {
		t.Error("a subtitle removed after the restore came back")
	}
}

func TestCheckBackupRefusesOtherFiles(t *testing.T) {
	path := filepath.Join(t.TempDir(), "notes.db")
	if err := os.WriteFile(path, []byte("not a database at all"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := CheckBackup(path); err == nil {
		t.Fatal("a text file passed as a backup")
	}
}
