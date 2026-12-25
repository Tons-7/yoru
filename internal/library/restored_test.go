package library

import (
	"context"
	"net/http/httptest"
	"os"
	"path/filepath"
	"testing"
	"time"

	"yoru/internal/db"
	"yoru/internal/store"
	"yoru/internal/torrent"
)

func adoptNow(t *testing.T) {
	t.Helper()
	old := adoptAfter
	adoptAfter = 0
	t.Cleanup(func() { adoptAfter = old })
}

func keptHashes(t *testing.T, st *store.Store) map[string]bool {
	t.Helper()
	rows, err := st.CacheEntries(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	out := map[string]bool{}
	for _, e := range rows {
		out[e.InfoHash] = e.Kept
	}
	return out
}

func overBudget(t *testing.T, c *Cache, st *store.Store, engine *fakeEngine, hashes ...string) {
	t.Helper()
	if err := st.SetSetting(context.Background(), "cache.budget_bytes", "10"); err != nil {
		t.Fatal(err)
	}
	for _, h := range hashes {
		engine.finished[h] = true
		if err := os.WriteFile(filepath.Join(c.dir, h), make([]byte, 64<<10), 0o644); err != nil {
			t.Fatal(err)
		}
	}
}

func earlierDatabase(t *testing.T, kept map[string]bool) string {
	t.Helper()
	path := filepath.Join(t.TempDir(), "yoru.db")
	conn, err := db.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	if err := conn.Migrate(); err != nil {
		t.Fatal(err)
	}
	st := store.New(conn)
	for hash, on := range kept {
		record(t, st, hash, hash, 0)
		if _, err := st.KeepDownload(context.Background(), hash, on); err != nil {
			t.Fatal(err)
		}
	}
	conn.Close()
	return path
}

func TestARestoredBackupKeepsTheDownloadsKeptSince(t *testing.T) {
	ctx := t.Context()
	c, st, engine := ownedFixture(t)
	engine.ids = map[int]string{1: "since", 2: "streamed", 3: "later", 4: "unknown"}
	overBudget(t, c, st, engine, "since", "streamed", "later", "unknown")
	record(t, st, "later", "later", 0)
	st.SetSetting(ctx, db.PreviousSetting,
		earlierDatabase(t, map[string]bool{"since": true, "streamed": false, "later": true}))

	adoptNow(t)
	adoptAfter = time.Hour
	if _, err := c.Tidy(ctx); err != nil {
		t.Fatal(err)
	}
	if len(engine.deleted) != 0 {
		t.Fatalf("deleted %v before knowing what was kept", engine.deleted)
	}
	adoptAfter = 0
	for range 2 {
		if _, err := c.Tidy(ctx); err != nil {
			t.Fatal(err)
		}
	}
	for _, hash := range []string{"since", "later", "unknown"} {
		if engine.wasDeleted(hash) || !keptHashes(t, st)[hash] {
			t.Errorf("%s: deleted %v, kept %v; want it kept", hash, engine.wasDeleted(hash), keptHashes(t, st)[hash])
		}
	}
	if !engine.wasDeleted("streamed") {
		t.Error("what was only streamed before the restore no longer makes room")
	}
	if v, _ := st.Setting(ctx, db.PreviousSetting); v != "" {
		t.Errorf("the check never ended: %q", v)
	}
}

func TestANewDatabaseKeepsTheDownloadsItFinds(t *testing.T) {
	ctx := t.Context()
	adoptNow(t)
	c, st, engine := ownedFixture(t)
	engine.ids = map[int]string{1: "found"}
	overBudget(t, c, st, engine, "found")
	st.SetSetting(ctx, db.PreviousSetting, "none")
	for range 2 {
		if _, err := c.Sweep(ctx); err != nil {
			t.Fatal(err)
		}
	}
	if engine.wasDeleted("found") || !keptHashes(t, st)["found"] {
		t.Error("a new database deleted a download it did not know")
	}

	engine.mu.Lock()
	engine.ids[2] = "leftover"
	engine.mu.Unlock()
	overBudget(t, c, st, engine, "leftover")
	if _, err := c.Sweep(ctx); err != nil {
		t.Fatal(err)
	}
	if !engine.wasDeleted("leftover") {
		t.Error("an ordinary leftover is held outside the budget")
	}
}

func TestNothingIsDeletedWhileAnotherDatabaseSettlesIn(t *testing.T) {
	ctx := t.Context()
	c, st, _ := ownedFixture(t)
	record(t, st, "abc", "abc", 0)
	st.SetSetting(ctx, "cache.budget_bytes", "10")
	st.SetCacheBytes(ctx, "abc", 0, 1<<20, true)
	st.SetSetting(ctx, db.PreviousSetting, "none")
	if c.MakeRoom(ctx, 5, 1) {
		t.Error("made room before the downloads were known")
	}
	if n := remaining(t, st); n != 1 {
		t.Fatalf("%d downloads left, want 1", n)
	}
	st.SetSetting(ctx, db.PreviousSetting, "")
	if !c.MakeRoom(ctx, 5, 1) || remaining(t, st) != 0 {
		t.Error("room is no longer made afterwards")
	}
}

func TestAnotherEpisodesFolderKeepsTheRecordOfKeptDownloads(t *testing.T) {
	ctx := t.Context()
	c, st, engine := restartFixture(t, 0)
	engine.ids[7] = "kept"
	record(t, st, "kept", "kept.mkv", 0)
	record(t, st, "cached", "cached.mkv", 0)
	st.KeepDownload(ctx, "kept", true)
	passes(t, c, 1)

	home := c.dir
	c.dir = t.TempDir()
	engine.mu.Lock()
	engine.ids = map[int]string{9: "new"}
	engine.mu.Unlock()
	record(t, st, "new", "new.mkv", 0)
	passes(t, c, 3)
	left := keptHashes(t, st)
	if _, ok := left["kept"]; !ok {
		t.Fatal("a kept download was forgotten because the episodes folder is another one")
	}
	if _, ok := left["cached"]; ok {
		t.Error("ordinary cache of the other folder stays on record")
	}

	c.dir = home
	passes(t, c, 3)
	if _, ok := keptHashes(t, st)["kept"]; ok {
		t.Error("back in its own folder, a download that is really gone stays on record")
	}
}

func TestMakingRoomStopsWhenTheDatabaseCannotBeWritten(t *testing.T) {
	ctx := t.Context()
	engine := newFakeEngine()
	c, st, conn := breakableFixture(t, engine)
	engine.ids = map[int]string{1: "a", 2: "b", 3: "c"}
	for _, h := range []string{"a", "b", "c"} {
		record(t, st, h, h, 0)
		st.SetCacheBytes(ctx, h, 0, 1<<20, true)
		engine.finished[h] = true
	}
	st.SetSetting(ctx, "cache.budget_bytes", "10")
	if _, err := conn.W.Exec(`CREATE TRIGGER full BEFORE DELETE ON cache_entry BEGIN SELECT RAISE(FAIL, 'database or disk is full'); END`); err != nil {
		t.Fatal(err)
	}
	if c.MakeRoom(ctx, 5, 99) {
		t.Error("room was reported though nothing could be written down")
	}
	engine.mu.Lock()
	defer engine.mu.Unlock()
	if len(engine.deleted) != 1 {
		t.Fatalf("deleted %v, want one and then a stop", engine.deleted)
	}
}

func TestAKeptPackStaysKeptOnceAnEpisodePlays(t *testing.T) {
	ctx := t.Context()
	_, st, _ := ownedFixture(t)
	if err := st.TrackTorrent(ctx, "pack", 1, "Pack"); err != nil {
		t.Fatal(err)
	}
	if _, err := st.KeepDownload(ctx, "pack", true); err != nil {
		t.Fatal(err)
	}
	if err := st.RecordTorrent(ctx, store.TorrentRecord{AnimeID: 5, EpKey: "3", InfoHash: "pack", EngineID: 1, Name: "Pack", FileIndex: 2}); err != nil {
		t.Fatal(err)
	}
	if !keptHashes(t, st)["pack"] {
		t.Fatal("playing an episode dropped the Kept mark")
	}
}

func breakableFixture(t *testing.T, engine *fakeEngine) (*Cache, *store.Store, *db.DB) {
	t.Helper()
	srv := httptest.NewServer(engine.handler())
	t.Cleanup(srv.Close)
	conn, err := db.Open(filepath.Join(t.TempDir(), "test.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { conn.Close() })
	if err := conn.Migrate(); err != nil {
		t.Fatal(err)
	}
	st := store.New(conn)
	c := NewCache(st, torrent.NewClient(srv.URL), t.TempDir(), discard())
	engine.folder = c.dir
	return c, st, conn
}
