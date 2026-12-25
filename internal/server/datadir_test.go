package server

import (
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"yoru/internal/config"
	"yoru/internal/db"
	"yoru/internal/proc"
	"yoru/internal/store"
)

func TestSetDataDirCopiesTheDatabaseAndWritesConfig(t *testing.T) {
	root := t.TempDir()
	t.Setenv("YORU_ROOT", root)
	t.Setenv("LOCALAPPDATA", filepath.Join(root, "appdata"))
	cfg, err := config.Load()
	if err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(cfg.DatabasePath(), []byte("history"), 0o600); err != nil {
		t.Fatal(err)
	}
	h := newHarness(t, cfg, nil)
	h.store.SetSetting(t.Context(), "marker", "history")

	post := func(path string, extra ...string) *httptest.ResponseRecorder {
		body := `{"path":"` + path + `"` + strings.Join(extra, "") + `}`
		req := httptest.NewRequest(http.MethodPost, "/api/setup/data-dir", strings.NewReader(body))
		req.RemoteAddr = "127.0.0.1:1"
		req.Host = "127.0.0.1:4321"
		rec := httptest.NewRecorder()
		h.handler.ServeHTTP(rec, req)
		return rec
	}

	if rec := post("data"); rec.Code != http.StatusOK || !strings.Contains(rec.Body.String(), `"copied":true`) {
		t.Fatalf("status %d: %s", rec.Code, rec.Body.String())
	}
	copied, err := db.Open(filepath.Join(root, "data", "yoru.db"))
	if err != nil {
		t.Fatal(err)
	}
	got, _ := store.New(copied).Setting(t.Context(), "marker")
	copied.Close()
	if got != "history" {
		t.Errorf("database not copied: marker = %q", got)
	}
	if again, _ := config.Load(); again.DataDir() != filepath.Join(root, "data") {
		t.Errorf("config.toml not updated: %q", again.DataDir())
	}
	h.store.SetSetting(t.Context(), "marker", "written while closing")
	h.server.FinishMove(t.Context())
	moved, err := db.Open(filepath.Join(root, "data", "yoru.db"))
	if err != nil {
		t.Fatal(err)
	}
	got, _ = store.New(moved).Setting(t.Context(), "marker")
	moved.Close()
	if got != "written while closing" {
		t.Errorf("what was written before the restart is missing from the new folder: marker = %q", got)
	}

	other := filepath.Join(root, "other")
	os.Mkdir(other, 0o755)
	theirs, err := db.Open(filepath.Join(other, "yoru.db"))
	if err != nil {
		t.Fatal(err)
	}
	if err := theirs.Migrate(); err != nil {
		t.Fatal(err)
	}
	store.New(theirs).SetSetting(t.Context(), "marker", "theirs")
	theirs.Close()
	if rec := post("other"); rec.Code != http.StatusConflict || !strings.Contains(rec.Body.String(), `"existing":true`) {
		t.Fatalf("unconfirmed switch: status %d: %s", rec.Code, rec.Body.String())
	}
	if again, _ := config.Load(); again.DataDir() != filepath.Join(root, "data") {
		t.Errorf("an unconfirmed switch changed config.toml: %q", again.DataDir())
	}
	if rec := post("other", `,"useExisting":true`); rec.Code != http.StatusOK || !strings.Contains(rec.Body.String(), `"copied":false`) {
		t.Fatalf("status %d: %s", rec.Code, rec.Body.String())
	}
	h.server.FinishMove(t.Context())
	if theirs, err = db.Open(filepath.Join(other, "yoru.db")); err != nil {
		t.Fatal(err)
	}
	defer theirs.Close()
	if got, _ := store.New(theirs).Setting(t.Context(), "marker"); got != "theirs" {
		t.Errorf("an existing database was overwritten: marker = %q", got)
	}
}

func TestAMoveTakesTheSubtitlesAndCertificatesAlong(t *testing.T) {
	root := t.TempDir()
	h := newHarness(t, config.Config{}.WithDataDir(filepath.Join(root, "old")), nil)
	for path, body := range map[string]string{
		"old/subtitles/1-1.json":     "mine",
		"old/subtitles/1-2.json":     "old copy",
		"old/certs/acme/name/a.key":  "key",
		"old/certs/locks/issue.lock": "held",
		"new/subtitles/1-2.json":     "already there",
	} {
		path = filepath.Join(root, filepath.FromSlash(path))
		os.MkdirAll(filepath.Dir(path), 0o755)
		if err := os.WriteFile(path, []byte(body), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	target := filepath.Join(root, "new", "yoru.db")
	h.server.movedTo.Store(&target)
	h.server.FinishMove(t.Context())
	for path, want := range map[string]string{
		"new/subtitles/1-1.json":    "mine",
		"new/subtitles/1-2.json":    "already there",
		"new/certs/acme/name/a.key": "key",
		"old/subtitles/1-1.json":    "mine",
	} {
		if got, _ := os.ReadFile(filepath.Join(root, filepath.FromSlash(path))); string(got) != want {
			t.Errorf("%s = %q, want %q", path, got, want)
		}
	}
	if fileExists(filepath.Join(root, "new", "certs", "locks", "issue.lock")) {
		t.Error("a held lock was copied")
	}
	if !fileExists(target) {
		t.Error("the database was not copied")
	}
}

func TestAMoveHoldsTheNewFolderUntilItsLastCopy(t *testing.T) {
	root := t.TempDir()
	t.Setenv("YORU_ROOT", root)
	t.Setenv("LOCALAPPDATA", filepath.Join(root, "appdata"))
	cfg, err := config.Load()
	if err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(cfg.DatabasePath(), []byte("history"), 0o600); err != nil {
		t.Fatal(err)
	}
	h := newHarness(t, cfg, nil)
	post := func(path string) *httptest.ResponseRecorder {
		req := httptest.NewRequest(http.MethodPost, "/api/setup/data-dir", strings.NewReader(`{"path":"`+path+`"}`))
		req.RemoteAddr = "127.0.0.1:1"
		req.Host = "127.0.0.1:4321"
		rec := httptest.NewRecorder()
		h.handler.ServeHTTP(rec, req)
		return rec
	}
	lock := filepath.Join(root, "data", "yoru.lock")

	if rec := post("data"); rec.Code != http.StatusOK || !strings.Contains(rec.Body.String(), `"copied":true`) {
		t.Fatalf("status %d: %s", rec.Code, rec.Body.String())
	}
	if unlock, err := proc.Lock(lock); err == nil {
		unlock()
		t.Fatal("a Yoru started in the new folder before the last copy was written")
	}
	if rec := post("data"); rec.Code != http.StatusOK || !strings.Contains(rec.Body.String(), `"copied":true`) {
		t.Fatalf("choosing the same folder again: status %d: %s", rec.Code, rec.Body.String())
	}
	h.store.SetSetting(t.Context(), "marker", "written while closing")
	h.server.FinishMove(t.Context())
	moved, err := db.Open(filepath.Join(root, "data", "yoru.db"))
	if err != nil {
		t.Fatal(err)
	}
	got, _ := store.New(moved).Setting(t.Context(), "marker")
	moved.Close()
	if got != "written while closing" {
		t.Errorf("choosing the folder again dropped the last copy: marker = %q", got)
	}
	unlock, err := proc.Lock(lock)
	if err != nil {
		t.Fatalf("the new folder stays locked after the last copy: %v", err)
	}

	if rec := post("data2"); rec.Code != http.StatusOK {
		t.Fatalf("status %d: %s", rec.Code, rec.Body.String())
	}
	h.server.FinishMove(t.Context())
	busy := filepath.Join(root, "busy")
	os.Mkdir(busy, 0o755)
	held, err := proc.Lock(filepath.Join(busy, "yoru.lock"))
	if err != nil {
		t.Fatal(err)
	}
	defer held()
	if rec := post("busy"); rec.Code != http.StatusConflict {
		t.Errorf("moved into a folder another Yoru uses: status %d: %s", rec.Code, rec.Body.String())
	}
	unlock()
}
