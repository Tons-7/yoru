package db

import (
	"database/sql"
	"errors"
	"io"
	"io/fs"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"time"

	"modernc.org/sqlite"
	sqlite3 "modernc.org/sqlite/lib"
)

const damagedCopy = ".damaged"

func Damaged(dbPath string, cause error) bool {
	if saysDamaged(cause) {
		return true
	}
	if _, err := os.Stat(dbPath); err != nil {
		return false
	}
	conn, err := sql.Open("sqlite", dbPath+"?_pragma=query_only(1)&_pragma=busy_timeout(5000)")
	if err != nil {
		return false
	}
	defer conn.Close()
	var result string
	if err := conn.QueryRow(`PRAGMA quick_check(1)`).Scan(&result); err != nil {
		return saysDamaged(err)
	}
	return result != "ok"
}

func saysDamaged(err error) bool {
	e, ok := errors.AsType[*sqlite.Error](err)
	return ok && (e.Code()&0xff == sqlite3.SQLITE_CORRUPT || e.Code()&0xff == sqlite3.SQLITE_NOTADB)
}

type Copy struct {
	Path string
	At   time.Time
}

func LastGoodCopy(dbPath, downloads string) Copy {
	paths := beside(dbPath, ".pre-*.bak")
	if downloads != "" {
		saved, _ := fs.Glob(os.DirFS(downloads), strings.TrimSuffix(filepath.Base(dbPath), ".db")+"-backup-*.db")
		for _, name := range saved {
			paths = append(paths, filepath.Join(downloads, name))
		}
	}
	var copies []Copy
	for _, path := range paths {
		if info, err := os.Stat(path); err == nil && info.Mode().IsRegular() {
			copies = append(copies, Copy{path, info.ModTime()})
		}
	}
	slices.SortFunc(copies, func(a, b Copy) int { return b.At.Compare(a.At) })
	for _, c := range copies {
		if CheckBackup(c.Path) == nil {
			return c
		}
	}
	return Copy{}
}

func SetDamagedAside(dbPath string) (string, error) {
	aside := freeCopyPath(dbPath, damagedCopy)
	return aside, moveDatabase(dbPath, aside)
}

func ReplaceDamaged(dbPath, good string) (string, error) {
	tmp, err := os.CreateTemp(filepath.Dir(dbPath), ".restore-*.db")
	if err != nil {
		return "", err
	}
	ready := tmp.Name()
	defer os.Remove(ready)
	if err := copyInto(tmp, good); err != nil {
		return "", err
	}
	if err := CheckBackup(ready); err != nil {
		return "", err
	}
	if err := NotePrevious(ready, ""); err != nil {
		return "", err
	}
	aside := freeCopyPath(dbPath, damagedCopy)
	return aside, swapIn(ready, dbPath, aside)
}

func copyInto(to *os.File, from string) error {
	in, err := os.Open(from)
	if err != nil {
		return errors.Join(err, to.Close())
	}
	defer in.Close()
	_, err = io.Copy(to, in)
	if err == nil {
		err = to.Sync()
	}
	return errors.Join(err, to.Close())
}
