package db

import (
	"cmp"
	"database/sql"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"strings"
	"time"

	"github.com/pressly/goose/v3"
)

var (
	ErrNotBackup   = errors.New("this file is not a Yoru backup")
	ErrNewerBackup = errors.New("this backup comes from a newer Yoru; update first")
)

func RestorePath(dbPath string) string { return dbPath + ".restore" }

func CheckBackup(path string) error {
	conn, err := sql.Open("sqlite", path+"?_pragma=query_only(1)")
	if err != nil {
		return ErrNotBackup
	}
	defer conn.Close()
	var result string
	if err := conn.QueryRow(`PRAGMA quick_check`).Scan(&result); err != nil || result != "ok" {
		return ErrNotBackup
	}
	var version int64
	if err := conn.QueryRow(`SELECT coalesce(max(version_id), 0) FROM goose_db_version WHERE is_applied = 1`).Scan(&version); err != nil || version == 0 {
		return ErrNotBackup
	}
	goose.SetBaseFS(migrations)
	all, err := goose.CollectMigrations("migrations", 0, goose.MaxVersion)
	if err != nil {
		return err
	}
	last, err := all.Last()
	if err != nil {
		return err
	}
	if version > last.Version {
		return ErrNewerBackup
	}
	var anime int
	if err := conn.QueryRow(`SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'anime'`).Scan(&anime); err != nil || anime == 0 {
		return ErrNotBackup
	}
	return nil
}

func ApplyPendingRestore(dbPath string) (bool, error) {
	pending := RestorePath(dbPath)
	if _, err := os.Stat(pending); err != nil {
		return false, nil
	}
	if err := CheckBackup(pending); err != nil {
		os.Remove(pending)
		return false, err
	}
	before := ""
	if _, err := os.Stat(dbPath); err == nil {
		before = freeCopyPath(dbPath, beforeRestore)
	}
	if err := NotePrevious(pending, before); err != nil {
		return false, setAside(pending, err)
	}
	if err := swapIn(pending, dbPath, before); err != nil {
		return false, setAside(pending, err)
	}
	dropOldCopies(dbPath, before)
	return true, nil
}

func swapIn(ready, dbPath, aside string) error {
	if aside != "" {
		if err := moveDatabase(dbPath, aside); err != nil {
			return err
		}
	}
	for _, side := range []string{"-wal", "-shm"} {
		os.Remove(dbPath + side)
	}
	if err := renameSoon(ready, dbPath); err != nil {
		if aside != "" {
			err = errors.Join(err, moveDatabase(aside, dbPath))
		}
		return err
	}
	return nil
}

const (
	PreviousSetting = "cache.previous_database"
	FolderSetting   = "cache.folder"
)

const beforeRestore = ".before-restore"

const copiesKept = 30 * 24 * time.Hour

var (
	renameTries = 25
	rename      = os.Rename
)

func freeCopyPath(dbPath, kind string) string {
	base := dbPath + kind + "-" + time.Now().Format("20060102-150405")
	path := base
	for n := 2; ; n++ {
		if _, err := os.Stat(path); errors.Is(err, fs.ErrNotExist) {
			return path
		}
		path = fmt.Sprintf("%s-%d", base, n)
	}
}

func setAside(pending string, cause error) error {
	failed := pending + "-failed"
	os.Remove(failed)
	if err := os.Rename(pending, failed); err != nil {
		return errors.Join(cause, os.Remove(pending))
	}
	return cause
}

func renameSoon(from, to string) error {
	for try := 1; ; try++ {
		err := rename(from, to)
		if err == nil || errors.Is(err, fs.ErrNotExist) || try >= renameTries {
			return err
		}
		time.Sleep(200 * time.Millisecond)
	}
}

func moveDatabase(from, to string) error {
	var moved []string
	for _, side := range []string{"", "-wal", "-shm"} {
		err := renameSoon(from+side, to+side)
		if err == nil {
			moved = append(moved, side)
			continue
		}
		if side != "" && errors.Is(err, fs.ErrNotExist) {
			continue
		}
		for _, back := range moved {
			err = errors.Join(err, os.Rename(to+back, from+back))
		}
		return err
	}
	return nil
}

func dropOldCopies(dbPath, keep string) {
	for _, path := range beside(dbPath, beforeRestore+"*") {
		if strings.HasSuffix(path, "-wal") || strings.HasSuffix(path, "-shm") || path == keep {
			continue
		}
		info, err := os.Stat(path)
		if err != nil || time.Since(madeAt(path, dbPath, info.ModTime())) < copiesKept {
			continue
		}
		for _, side := range []string{"", "-wal", "-shm"} {
			os.Remove(path + side)
		}
	}
}

func madeAt(path, dbPath string, modified time.Time) time.Time {
	stamp := strings.TrimPrefix(path, dbPath+beforeRestore+"-")
	if len(stamp) >= 15 {
		if at, err := time.ParseInLocation("20060102-150405", stamp[:15], time.Local); err == nil {
			return at
		}
	}
	return modified
}

func NotePrevious(path, previous string) error {
	conn, err := sql.Open("sqlite", path+"?_pragma=busy_timeout(5000)")
	if err != nil {
		return err
	}
	defer conn.Close()
	if _, err := conn.Exec(`
		INSERT INTO setting (key, value) VALUES (?, ?)
		ON CONFLICT(key) DO UPDATE SET value = excluded.value`, PreviousSetting, cmp.Or(previous, "none")); err != nil {
		return err
	}
	_, err = conn.Exec(`DELETE FROM setting WHERE key = ?`, FolderSetting)
	return err
}

func DownloadsIn(path string) (map[string]bool, error) {
	if _, err := os.Stat(path); err != nil {
		return nil, err
	}
	conn, err := sql.Open("sqlite", path+"?_pragma=query_only(1)&_pragma=busy_timeout(5000)")
	if err != nil {
		return nil, err
	}
	defer conn.Close()
	rows, err := conn.Query(`SELECT lower(info_hash), max(kept) FROM cache_entry GROUP BY lower(info_hash)`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	kept := map[string]bool{}
	for rows.Next() {
		var hash string
		var on int
		if err := rows.Scan(&hash, &on); err != nil {
			return nil, err
		}
		kept[hash] = on == 1
	}
	return kept, rows.Err()
}
