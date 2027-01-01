package db

import (
	"context"
	"database/sql"
	"embed"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"time"

	"github.com/pressly/goose/v3"
	"modernc.org/sqlite"
	sqlite3 "modernc.org/sqlite/lib"
)

//go:embed migrations/*.sql
var migrations embed.FS

const pragmas = "_pragma=journal_mode(WAL)" +
	"&_pragma=busy_timeout(5000)" +
	"&_pragma=synchronous(NORMAL)" +
	"&_pragma=foreign_keys(1)" +
	"&_pragma=temp_store(MEMORY)" +
	"&_pragma=cache_size(-32000)" +
	"&_pragma=journal_size_limit(67108864)"

type DB struct {
	W *sql.DB
	R *sql.DB

	dsn    string
	path   string
	writes writes
}

func Open(path string) (*DB, error) {
	dsn := path + "?" + pragmas

	write, err := sql.Open("sqlite", dsn)
	if err != nil {
		return nil, err
	}
	write.SetMaxOpenConns(1)
	write.SetMaxIdleConns(1)
	if err := write.Ping(); err != nil {
		write.Close()
		return nil, fmt.Errorf("open %s: %w", path, err)
	}
	if runtime.GOOS != "windows" {
		for _, name := range []string{path, path + "-wal", path + "-shm"} {
			os.Chmod(name, 0o600)
		}
	}

	read, err := sql.Open("sqlite", dsn+"&_pragma=query_only(1)")
	if err != nil {
		write.Close()
		return nil, err
	}
	readers := max(4, runtime.NumCPU())
	read.SetMaxOpenConns(readers)
	read.SetMaxIdleConns(readers)
	read.SetConnMaxIdleTime(5 * time.Minute)
	if err := read.Ping(); err != nil {
		write.Close()
		read.Close()
		return nil, fmt.Errorf("open %s for reading: %w", path, err)
	}

	d := &DB{W: write, R: read, dsn: dsn, path: path}
	if err := d.tellWrites(); err != nil {
		write.Close()
		read.Close()
		return nil, fmt.Errorf("listen to %s: %w", path, err)
	}
	return d, nil
}

func Full(err error) bool {
	e, ok := errors.AsType[*sqlite.Error](err)
	return ok && e.Code()&0xff == sqlite3.SQLITE_FULL
}

func (d *DB) Close() error {
	d.W.Exec("PRAGMA optimize")
	return errors.Join(d.R.Close(), d.W.Close())
}

func (d *DB) SnapshotTo(ctx context.Context, path string) error {
	own, err := sql.Open("sqlite", d.dsn)
	if err != nil {
		return err
	}
	defer own.Close()
	own.SetMaxOpenConns(1)
	_, err = own.ExecContext(ctx, `VACUUM INTO ?`, path)
	return err
}

func (d *DB) Migrate() error {
	if err := prepareGoose(); err != nil {
		return err
	}
	migrator, err := d.migrator()
	if err != nil {
		return err
	}
	defer migrator.Close()

	from, err := goose.GetDBVersion(migrator)
	if err != nil {
		return err
	}
	all, err := goose.CollectMigrations("migrations", 0, goose.MaxVersion)
	if err != nil {
		return err
	}
	last, err := all.Last()
	if err != nil {
		return err
	}
	if from >= last.Version {
		var read float64
		if err := migrator.QueryRow(`SELECT total(length(value)) FROM setting`).Scan(&read); err != nil {
			return fmt.Errorf("read the settings: %w", err)
		}
		d.dropSnapshotsBelow(last.Version)
		return nil
	}

	snapshot := ""
	if from > 0 && d.path != "" {
		snapshot = fmt.Sprintf("%s.pre-%d.bak", d.path, from)
		fresh := snapshot + ".new"
		os.Remove(fresh)
		_, err := migrator.Exec(`VACUUM INTO ?`, fresh)
		if err == nil {
			err = os.Rename(fresh, snapshot)
		}
		if err != nil {
			os.Remove(fresh)
			return fmt.Errorf("copy the database before updating it: %w", err)
		}
		d.dropSnapshots(snapshot)
	}
	failed := func(err error) error {
		if snapshot != "" {
			return fmt.Errorf("%w (the database before this update is at %s)", err, snapshot)
		}
		return err
	}
	if err := goose.Up(migrator, "migrations"); err != nil {
		return failed(err)
	}
	var table, parent string
	var rowid sql.NullInt64
	var fkid int
	if err := migrator.QueryRow("PRAGMA foreign_key_check").Scan(&table, &rowid, &parent, &fkid); err == nil {
		return failed(fmt.Errorf("migration left a dangling foreign key in %s (row %d) to %s", table, rowid.Int64, parent))
	} else if !errors.Is(err, sql.ErrNoRows) {
		return failed(err)
	}
	if from == 0 {
		_, err = migrator.Exec(`
			UPDATE setting SET value = CASE key WHEN 'display.theme' THEN 'moon' ELSE 'true' END
			WHERE key IN ('playback.autoplay', 'display.theme')`)
	}
	return err
}

func (d *DB) migrator() (*sql.DB, error) {
	m, err := sql.Open("sqlite", d.dsn+"&_pragma=foreign_keys(0)")
	if err != nil {
		return nil, err
	}
	m.SetMaxOpenConns(1)
	return m, nil
}

func (d *DB) dropSnapshotsBelow(version int64) {
	if d.path == "" {
		return
	}
	var old []string
	for _, f := range beside(d.path, ".pre-*.bak") {
		var from int64
		if _, err := fmt.Sscanf(strings.TrimPrefix(f, d.path), ".pre-%d.bak", &from); err == nil && from < version {
			old = append(old, f)
		}
	}
	if len(old) == 0 {
		return
	}
	var state string
	if err := d.R.QueryRow(`PRAGMA quick_check(1)`).Scan(&state); err != nil || state != "ok" {
		return
	}
	for _, f := range old {
		os.Remove(f)
	}
}

func (d *DB) dropSnapshots(keep string) {
	if d.path == "" {
		return
	}
	for _, f := range beside(d.path, ".pre-*.bak") {
		if f != keep {
			os.Remove(f)
		}
	}
}

func beside(path, suffix string) []string {
	name := filepath.Base(path)
	found, _ := fs.Glob(os.DirFS(filepath.Dir(path)), name+suffix)
	for i, f := range found {
		found[i] = path + strings.TrimPrefix(f, name)
	}
	return found
}

func (d *DB) MigrateTo(version int64) error {
	if err := prepareGoose(); err != nil {
		return err
	}
	migrator, err := d.migrator()
	if err != nil {
		return err
	}
	defer migrator.Close()
	return goose.UpTo(migrator, "migrations", version)
}

func prepareGoose() error {
	goose.SetBaseFS(migrations)
	goose.SetLogger(goose.NopLogger())
	return goose.SetDialect("sqlite3")
}
