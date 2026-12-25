package db

import (
	"fmt"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"testing"

	"github.com/pressly/goose/v3"
)

func open(t *testing.T) *DB {
	t.Helper()
	conn, err := Open(filepath.Join(t.TempDir(), "test.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { conn.Close() })
	return conn
}

func migrated(t *testing.T) *DB {
	t.Helper()
	conn := open(t)
	if err := conn.Migrate(); err != nil {
		t.Fatal(err)
	}
	return conn
}

func TestOpenKeepsUnusualFolderNames(t *testing.T) {
	for _, name := range []string{"Anime #2", "c%20d", "100%"} {
		dir := filepath.Join(t.TempDir(), name)
		if err := os.Mkdir(dir, 0o755); err != nil {
			t.Fatal(err)
		}
		path := filepath.Join(dir, "yoru.db")
		conn, err := Open(path)
		if err != nil {
			t.Fatalf("%s: %v", name, err)
		}
		var file string
		conn.R.QueryRow(`SELECT file FROM pragma_database_list WHERE name = 'main'`).Scan(&file)
		var mode string
		conn.W.QueryRow(`PRAGMA journal_mode`).Scan(&mode)
		conn.Close()
		if !strings.EqualFold(filepath.Clean(file), filepath.Clean(path)) {
			t.Errorf("%s: opened %q, want %q", name, file, path)
		}
		if mode != "wal" {
			t.Errorf("%s: pragmas lost, journal_mode = %q", name, mode)
		}
	}
}

func TestOpenAppliesPragmas(t *testing.T) {
	conn := open(t)

	tests := []struct {
		pragma string
		want   string
	}{
		{"journal_mode", "wal"},
		{"foreign_keys", "1"},
		{"busy_timeout", "5000"},
		{"synchronous", "1"},
	}

	for _, tt := range tests {
		var got string
		if err := conn.W.QueryRow("PRAGMA " + tt.pragma).Scan(&got); err != nil {
			t.Fatalf("%s: %v", tt.pragma, err)
		}
		if got != tt.want {
			t.Errorf("%s = %q, want %q", tt.pragma, got, tt.want)
		}
	}
}

func TestConnectionPoolShape(t *testing.T) {
	conn := open(t)

	if got := conn.W.Stats().MaxOpenConnections; got != 1 {
		t.Errorf("writer pool = %d, want 1", got)
	}
	if got := conn.R.Stats().MaxOpenConnections; got < 4 || got < runtime.NumCPU() {
		t.Errorf("reader pool = %d, want at least max(4, NumCPU)", got)
	}
}

func TestReadHandleRejectsWrites(t *testing.T) {
	conn := migrated(t)

	_, err := conn.R.Exec(`INSERT INTO setting (key, value) VALUES ('x', 'y')`)
	if err == nil {
		t.Fatal("the read handle accepted a write")
	}

	if _, err := conn.W.Exec(`INSERT INTO setting (key, value) VALUES ('x', 'y')`); err != nil {
		t.Fatalf("the write handle rejected a write: %v", err)
	}
}

func TestReadHandleSeesCommittedWrites(t *testing.T) {
	conn := migrated(t)

	if _, err := conn.W.Exec(`INSERT INTO setting (key, value) VALUES ('k', 'v')`); err != nil {
		t.Fatal(err)
	}

	var got string
	if err := conn.R.QueryRow(`SELECT value FROM setting WHERE key = 'k'`).Scan(&got); err != nil {
		t.Fatal(err)
	}
	if got != "v" {
		t.Fatalf("read handle returned %q", got)
	}
}

func TestOpenRejectsUnwritablePath(t *testing.T) {
	if _, err := Open(filepath.Join(t.TempDir(), "missing", "dir", "x.db")); err == nil {
		t.Fatal("expected an error for a path whose parent does not exist")
	}
}

func TestMigrateIsIdempotent(t *testing.T) {
	conn := open(t)

	for i := range 3 {
		if err := conn.Migrate(); err != nil {
			t.Fatalf("run %d: %v", i+1, err)
		}
	}

	var applied, version int
	if err := conn.R.QueryRow(
		`SELECT count(*), coalesce(max(version_id), 0) FROM goose_db_version WHERE version_id > 0`,
	).Scan(&applied, &version); err != nil {
		t.Fatal(err)
	}
	if applied != version {
		t.Fatalf("%d rows for %d migrations; a migration was applied twice", applied, version)
	}
}

func TestMigrateCreatesSchema(t *testing.T) {
	conn := migrated(t)

	want := []string{
		"anime", "anime_fts", "episode", "filler", "skip_time", "list_entry",
		"playback", "torrent", "torrent_file", "cache_entry",
		"seadex", "follow", "setting", "http_cache",
		"download_queue", "up_next", "airing_delay", "push_subscription", "episode_score", "franchise",
		"tracker_push", "watch_time", "release_wait", "notified_release", "dead_anime",
	}
	for _, table := range want {
		var name string
		if err := conn.R.QueryRow(`SELECT name FROM sqlite_master WHERE name = ?`, table).Scan(&name); err != nil {
			t.Errorf("table %q missing: %v", table, err)
		}
	}
	for _, table := range []string{"watch_session", "release", "job", "home_widget", "image_cache"} {
		var n int
		conn.R.QueryRow(`SELECT count(*) FROM sqlite_master WHERE name = ?`, table).Scan(&n)
		if n != 0 {
			t.Errorf("table %q still exists", table)
		}
	}
}

func TestStrictTablesRejectWrongTypes(t *testing.T) {
	conn := migrated(t)

	_, err := conn.W.Exec(
		`INSERT INTO anime (id, title_romaji, synced_at) VALUES (?, ?, ?)`,
		1, "Frieren", "not-a-number")
	if err == nil {
		t.Fatal("a text value was accepted into an INTEGER column")
	}
}

func TestForeignKeysAreEnforced(t *testing.T) {
	conn := migrated(t)

	_, err := conn.W.Exec(`INSERT INTO list_entry (id, anime_id, local_updated_at) VALUES (1, 999, 0)`)
	if err == nil {
		t.Fatal("an entry referencing a missing anime was accepted")
	}
}

func TestCloseReleasesBothHandles(t *testing.T) {
	conn, err := Open(filepath.Join(t.TempDir(), "test.db"))
	if err != nil {
		t.Fatal(err)
	}
	if err := conn.Close(); err != nil {
		t.Fatal(err)
	}

	if err := conn.W.Ping(); err == nil {
		t.Error("write handle still open")
	}
	if err := conn.R.Ping(); err == nil {
		t.Error("read handle still open")
	}
}

func TestAnUpdateKeepsACopyOfTheDatabaseUntilTheNextCleanStart(t *testing.T) {
	path := filepath.Join(t.TempDir(), "test.db")
	conn, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	if err := conn.MigrateTo(30); err != nil {
		t.Fatal(err)
	}
	if err := conn.Migrate(); err != nil {
		t.Fatal(err)
	}
	snapshot := path + ".pre-30.bak"
	if _, err := os.Stat(snapshot); err != nil {
		t.Fatalf("no copy before the update: %v", err)
	}
	if err := conn.Migrate(); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(snapshot); !os.IsNotExist(err) {
		t.Errorf("the copy outlived a clean start: %v", err)
	}
}

func TestTheOldVersionKeepsTheCopyAFailedUpdateNamed(t *testing.T) {
	dir := filepath.Join(t.TempDir(), "Yoru [data]")
	if err := os.Mkdir(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(dir, "test.db")
	conn, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	if err := conn.Migrate(); err != nil {
		t.Fatal(err)
	}
	all, err := goose.CollectMigrations("migrations", 0, goose.MaxVersion)
	if err != nil {
		t.Fatal(err)
	}
	last, _ := all.Last()
	named := fmt.Sprintf("%s.pre-%d.bak", path, last.Version)
	older := path + ".pre-30.bak"
	for _, p := range []string{named, older} {
		if err := os.WriteFile(p, []byte("copy"), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	if err := conn.Migrate(); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(named); err != nil {
		t.Errorf("the copy the error message names is gone: %v", err)
	}
	if _, err := os.Stat(older); !os.IsNotExist(err) {
		t.Errorf("a copy from an earlier update stays: %v", err)
	}
}

func TestMigrationReportsADanglingReference(t *testing.T) {
	conn := open(t)
	if err := conn.MigrateTo(30); err != nil {
		t.Fatal(err)
	}
	for _, q := range []string{
		`PRAGMA foreign_keys = OFF`,
		`INSERT INTO follow (anime_id, created_at) VALUES (999, 1)`,
		`PRAGMA foreign_keys = ON`,
	} {
		if _, err := conn.W.Exec(q); err != nil {
			t.Fatal(err)
		}
	}
	if err := conn.Migrate(); err == nil || !strings.Contains(err.Error(), "dangling foreign key in follow") {
		t.Fatalf("err = %v, want the dangling row named", err)
	}
}

func TestStrayFilmEpisodesAreRemoved(t *testing.T) {
	conn := open(t)
	if err := conn.MigrateTo(30); err != nil {
		t.Fatal(err)
	}
	for _, q := range []string{
		`INSERT INTO anime (id, title_romaji, format, episode_count, synced_at) VALUES
			(1, 'Film', 'MOVIE', 1, 0), (2, 'Show', 'TV', 12, 0), (3, 'Long film', 'MOVIE', 3, 0)`,
		`INSERT INTO episode (anime_id, ep_key, number, title_en) VALUES
			(1, '1', 1, NULL), (1, '2', 2, NULL), (1, '8', 8, NULL), (1, '5', 5, NULL), (1, '3', 3, 'Named'),
			(2, '2', 2, NULL), (3, '2', 2, NULL)`,
		`INSERT INTO playback (anime_id, ep_key, last_played_at) VALUES (1, '5', 0)`,
	} {
		if _, err := conn.W.Exec(q); err != nil {
			t.Fatal(err)
		}
	}
	if err := conn.Migrate(); err != nil {
		t.Fatal(err)
	}

	rows, err := conn.R.Query(`SELECT anime_id || ':' || ep_key FROM episode ORDER BY anime_id, number`)
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()
	var kept []string
	for rows.Next() {
		var k string
		if err := rows.Scan(&k); err != nil {
			t.Fatal(err)
		}
		kept = append(kept, k)
	}
	if got, want := strings.Join(kept, " "), "1:1 1:3 1:5 2:2 3:2"; got != want {
		t.Errorf("kept %q, want %q", got, want)
	}
}
