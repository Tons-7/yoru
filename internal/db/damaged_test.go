package db

import (
	"bytes"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func scribble(t *testing.T, path, table string) {
	t.Helper()
	d, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	var page, size int64
	if err := d.W.QueryRow(`SELECT rootpage FROM sqlite_master WHERE name = ?`, table).Scan(&page); err != nil {
		t.Fatal(err)
	}
	if err := d.W.QueryRow(`PRAGMA page_size`).Scan(&size); err != nil {
		t.Fatal(err)
	}
	d.Close()
	f, err := os.OpenFile(path, os.O_RDWR, 0)
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	if _, err := f.WriteAt(bytes.Repeat([]byte{0xA5}, int(size)), (page-1)*size); err != nil {
		t.Fatal(err)
	}
}

func startUp(path string) error {
	d, err := Open(path)
	if err != nil {
		return err
	}
	return errors.Join(d.Migrate(), d.Close())
}

func age(t *testing.T, path string, days int) {
	t.Helper()
	at := time.Now().AddDate(0, 0, -days)
	if err := os.Chtimes(path, at, at); err != nil {
		t.Fatal(err)
	}
}

func TestADamagedDatabaseIsToldFromOtherTrouble(t *testing.T) {
	dir := t.TempDir()
	garbage := filepath.Join(dir, "garbage.db")
	if err := os.WriteFile(garbage, bytes.Repeat([]byte("not a database "), 500), 0o600); err != nil {
		t.Fatal(err)
	}
	broken := map[string]string{"the whole file": garbage}
	for _, table := range []string{"setting", "goose_db_version"} {
		path := filepath.Join(dir, table+".db")
		marked(t, path, "mine")
		scribble(t, path, table)
		broken["the table "+table] = path
	}
	for name, path := range broken {
		if err := startUp(path); err == nil {
			t.Errorf("%s: Yoru started on it", name)
		} else if !Damaged(path, err) {
			t.Errorf("%s: not called damaged: %v", name, err)
		}
	}

	whole := filepath.Join(dir, "whole.db")
	marked(t, whole, "mine")
	if Damaged(whole, errors.New("the drive is full")) {
		t.Error("a whole database was called damaged")
	}
	missing := filepath.Join(dir, "missing.db")
	if Damaged(missing, fs.ErrNotExist) {
		t.Error("a missing database was called damaged")
	}
	if _, err := os.Stat(missing); err == nil {
		t.Error("looking for damage made a database")
	}
}

func TestTheLastGoodCopyIsTheNewestThatOpens(t *testing.T) {
	dir, downloads := t.TempDir(), t.TempDir()
	live := filepath.Join(dir, "yoru.db")
	if c := LastGoodCopy(live, downloads); c.Path != "" {
		t.Fatalf("found %s in empty folders", c.Path)
	}
	update := live + ".pre-60.bak"
	saved := filepath.Join(downloads, "yoru-backup-2026-12-20 (1).db")
	replaced := live + ".before-restore-20261224-120000"
	other := filepath.Join(downloads, "holiday.db")
	for path, days := range map[string]int{update: 9, saved: 5, replaced: 1, other: 1} {
		marked(t, path, filepath.Base(path))
		age(t, path, days)
	}
	cut := filepath.Join(downloads, "yoru-backup-2026-12-23.db")
	if err := os.WriteFile(cut, []byte("half a download"), 0o600); err != nil {
		t.Fatal(err)
	}
	if c := LastGoodCopy(live, downloads); c.Path != saved || time.Since(c.At) < 4*24*time.Hour {
		t.Errorf("chose %s from %v, want the newest whole backup", c.Path, c.At)
	}
	if c := LastGoodCopy(live, ""); c.Path != update {
		t.Errorf("without a downloads folder: chose %s", c.Path)
	}
}

func TestADamagedDatabaseIsKeptWhenACopyTakesItsPlace(t *testing.T) {
	dir := t.TempDir()
	live, good := filepath.Join(dir, "yoru.db"), filepath.Join(dir, "good.db")
	broken := bytes.Repeat([]byte("scrambled "), 900)
	if err := os.WriteFile(live, broken, 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(live+"-wal", []byte("last changes"), 0o600); err != nil {
		t.Fatal(err)
	}

	if _, err := ReplaceDamaged(live, live); err == nil {
		t.Error("a damaged copy was put in place")
	}
	real := rename
	t.Cleanup(func() { rename = real })
	marked(t, good, "good")
	tries := renameTries
	renameTries = 1
	t.Cleanup(func() { renameTries = tries })
	rename = func(from, to string) error {
		if to == live && from != live && !strings.Contains(from, damagedCopy) {
			return errors.New("another program has it open")
		}
		return real(from, to)
	}
	if _, err := ReplaceDamaged(live, good); err == nil {
		t.Error("a copy that could not be put in place was called done")
	}
	if got, _ := os.ReadFile(live); !bytes.Equal(got, broken) {
		t.Error("a copy that could not be put in place changed the database")
	}
	rename = real

	aside, err := ReplaceDamaged(live, good)
	if err != nil {
		t.Fatal(err)
	}
	if got, _ := os.ReadFile(aside); !bytes.Equal(got, broken) {
		t.Errorf("the damaged database is not whole at %q", aside)
	}
	if got, _ := os.ReadFile(aside + "-wal"); string(got) != "last changes" {
		t.Errorf("its last changes hold %q", got)
	}
	if a, b := markerOf(t, live), markerOf(t, good); a != "good" || b != "good" {
		t.Errorf("the database holds %q and the copy %q", a, b)
	}
	if left, _ := filepath.Glob(filepath.Join(dir, ".restore-*")); len(left) != 0 {
		t.Errorf("left behind: %v", left)
	}

	old := live + damagedCopy + "-20200101-120000"
	if err := os.WriteFile(old, broken, 0o600); err != nil {
		t.Fatal(err)
	}
	marked(t, RestorePath(live), "backup")
	if ok, err := ApplyPendingRestore(live); err != nil || !ok {
		t.Fatalf("restore = %v, %v", ok, err)
	}
	for _, path := range []string{old, aside} {
		if got, _ := os.ReadFile(path); !bytes.Equal(got, broken) {
			t.Errorf("a later restore touched the damaged database at %s", path)
		}
	}
}

func TestDamageNeverCostsTheCopyFromBeforeAnUpdate(t *testing.T) {
	t.Run("found at a normal start", func(t *testing.T) {
		live := filepath.Join(t.TempDir(), "yoru.db")
		marked(t, live, "mine")
		copied := live + ".pre-60.bak"
		marked(t, copied, "before")
		scribble(t, live, "setting")
		if err := startUp(live); err == nil {
			t.Fatal("Yoru started on damaged settings")
		}
		if got := markerOf(t, copied); got != "before" {
			t.Errorf("the copy holds %q", got)
		}
	})
	t.Run("found while updating", func(t *testing.T) {
		live := filepath.Join(t.TempDir(), "yoru.db")
		d, err := Open(live)
		if err != nil {
			t.Fatal(err)
		}
		if err := d.MigrateTo(60); err != nil {
			t.Fatal(err)
		}
		d.Close()
		older, same := live+".pre-55.bak", live+".pre-60.bak"
		for _, path := range []string{older, same} {
			marked(t, path, "before")
		}
		scribble(t, live, "anime")
		if err := startUp(live); err == nil {
			t.Fatal("a damaged database was updated")
		}
		for _, path := range []string{older, same} {
			if got := markerOf(t, path); got != "before" {
				t.Errorf("%s holds %q", fmt.Sprint(filepath.Base(path)), got)
			}
		}
	})
}

func TestDamageOutsideTheSettingsKeepsTheCopiesToo(t *testing.T) {
	live := filepath.Join(t.TempDir(), "yoru.db")
	marked(t, live, "mine")
	copied := live + ".pre-60.bak"
	marked(t, copied, "before")
	scribble(t, live, "notification")
	if err := startUp(live); err != nil {
		t.Fatal(err)
	}
	if got := markerOf(t, copied); got != "before" {
		t.Errorf("the copy holds %q", got)
	}
}
