package server

import (
	"encoding/json"
	"net/http"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"testing"

	"yoru/internal/config"
	"yoru/internal/db"
	"yoru/internal/library"
)

func movingHarness(t *testing.T) (*harness, string) {
	t.Helper()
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
	return newHarness(t, cfg, nil), root
}

func TestADamagedOrNewerHistoryIsNotSwitchedTo(t *testing.T) {
	h, root := movingHarness(t)
	before, _ := os.ReadFile(h.server.cfg.ConfigPath())

	damaged := filepath.Join(root, "damaged")
	os.Mkdir(damaged, 0o755)
	os.WriteFile(filepath.Join(damaged, "yoru.db"), []byte("theirs"), 0o600)

	newer := filepath.Join(root, "newer")
	os.Mkdir(newer, 0o755)
	conn, err := db.Open(filepath.Join(newer, "yoru.db"))
	if err != nil {
		t.Fatal(err)
	}
	if err := conn.Migrate(); err != nil {
		t.Fatal(err)
	}
	if _, err := conn.W.Exec(`INSERT INTO goose_db_version (version_id, is_applied) VALUES (99999, 1)`); err != nil {
		t.Fatal(err)
	}
	conn.Close()

	for folder, want := range map[string]string{"damaged": "damaged", "newer": "newer Yoru"} {
		code, body := h.call(t, "POST", "/api/setup/data-dir", `{"path":"`+folder+`","useExisting":true}`)
		if why, _ := body["error"].(string); code != http.StatusBadRequest || !strings.Contains(why, want) {
			t.Errorf("%s: %d %v, want 400 naming %q", folder, code, body, want)
		}
	}
	if after, _ := os.ReadFile(h.server.cfg.ConfigPath()); string(after) != string(before) {
		t.Error("config.toml points to a history Yoru can't open")
	}
}

func TestAMoveThatCannotBeSavedLeavesNoCopy(t *testing.T) {
	h, root := movingHarness(t)
	if err := os.Remove(h.server.cfg.ConfigPath()); err != nil {
		t.Fatal(err)
	}
	for range 2 {
		code, body := h.call(t, "POST", "/api/setup/data-dir", `{"path":"data"}`)
		why, _ := body["error"].(string)
		if code != http.StatusInternalServerError || !strings.Contains(why, "nothing was moved") || strings.Contains(why, "config.toml") {
			t.Fatalf("with no settings file to write: %d %v", code, body)
		}
	}
	for _, name := range []string{"yoru.db", "yoru.db.last"} {
		if fileExists(filepath.Join(root, "data", name)) {
			t.Errorf("%s was left behind; the next try offers it as an older history", name)
		}
	}
}

func TestAFolderThatCannotBeMadeIsExplained(t *testing.T) {
	h, root := movingHarness(t)
	if err := os.WriteFile(filepath.Join(root, "file"), nil, 0o600); err != nil {
		t.Fatal(err)
	}
	code, body := h.call(t, "POST", "/api/setup/data-dir", `{"path":"file/data"}`)
	if why, _ := body["error"].(string); code != http.StatusBadRequest || !strings.HasPrefix(why, "Yoru can't make that folder.") || strings.Contains(why, "mkdir") {
		t.Errorf("%d %v", code, body)
	}
}

func TestTheFolderInUseIsKnownUnderAnotherSpelling(t *testing.T) {
	h, root := movingHarness(t)
	other := filepath.Join(root, "APPDATA", "YORU")
	if _, err := os.Stat(other); err != nil {
		other = filepath.Join(root, "link")
		if err := os.Symlink(h.server.cfg.DataDir(), other); err != nil {
			t.Skip(err)
		}
	}
	code, body := h.call(t, "POST", "/api/setup/data-dir", `{"path":"`+filepath.ToSlash(other)+`"}`)
	if code != http.StatusOK || body["same"] != true {
		t.Errorf("%d %v, want the folder already in use", code, body)
	}
}

func TestAMoveTakesTheLookOfYorusOwnWindowAlong(t *testing.T) {
	root := t.TempDir()
	h := newHarness(t, config.Config{}.WithDataDir(filepath.Join(root, "old")), nil)
	store := filepath.Join("window", "Default", "Local Storage", "leveldb")
	write := func(folder, name, body string) {
		t.Helper()
		dir := filepath.Join(root, folder, store)
		os.MkdirAll(dir, 0o755)
		if err := os.WriteFile(filepath.Join(dir, name), []byte(body), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	write("old", "000003.log", "theme")
	move := func(folder string) {
		target := filepath.Join(root, folder, "yoru.db")
		os.MkdirAll(filepath.Dir(target), 0o755)
		h.server.movedTo.Store(&target)
		h.server.FinishMove(t.Context())
	}

	move("new")
	if got, _ := os.ReadFile(filepath.Join(root, "new", store, "000003.log")); string(got) != "theme" {
		t.Errorf("the window's settings stayed behind: %q", got)
	}
	write("used", "000009.log", "theirs")
	move("used")
	if fileExists(filepath.Join(root, "used", store, "000003.log")) {
		t.Error("two windows' settings were mixed in one folder")
	}
}

func TestSetupSaysWhenTheEpisodesFolderIsReadOnly(t *testing.T) {
	dir := t.TempDir()
	if why := readOnlyEpisodes(dir); why != "" {
		t.Errorf("a folder Yoru can write in: %q", why)
	}
	if why := readOnlyEpisodes(filepath.Join(dir, "not-connected")); why != "" {
		t.Errorf("a drive that isn't there is told elsewhere: %q", why)
	}
	locked := t.TempDir()
	if err := os.Mkdir(filepath.Join(locked, "yoru-cache.lock"), 0o755); err != nil {
		t.Fatal(err)
	}
	if why := readOnlyEpisodes(locked); !strings.Contains(why, "can't write in the episodes folder") {
		t.Errorf("a folder Yoru can't write in: %q", why)
	}
}

func TestSetupKnowsAPlayerInstalledOutsideYoru(t *testing.T) {
	outside, bin := t.TempDir(), t.TempDir()
	for dir, name := range map[string]string{outside: "mpv", bin: "cloudflared"} {
		if err := os.WriteFile(filepath.Join(dir, config.ExeName(name)), []byte("x"), 0o755); err != nil {
			t.Fatal(err)
		}
	}
	t.Setenv("PATH", outside)
	if runtime.GOOS == "windows" {
		t.Setenv("PATHEXT", ".EXE")
	}
	h := newHarness(t, config.Config{BinDir: bin}, nil)
	_, body := h.call(t, "GET", "/api/setup", "")
	for _, c := range body["components"].([]any) {
		c := c.(map[string]any)
		system := c["system"] == true
		switch c["name"] {
		case "mpv":
			if c["present"] != true || !system {
				t.Errorf("mpv from the PATH: %v", c)
			}
		case "cloudflared":
			if c["present"] != true || system {
				t.Errorf("cloudflared in Yoru's own folder: %v", c)
			}
		}
	}
}

func TestAPhoneLearnsHowManyFoldersThereAre(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	h.server.token = "s3cret"
	h.server.scanner = library.NewScanner(h.store, quiet)
	folder := filepath.ToSlash(t.TempDir())
	if code, body := h.call(t, "POST", "/api/local/paths", `{"paths":["`+folder+`"]}`); code != http.StatusOK {
		t.Fatalf("%d %v", code, body)
	}
	phone := newDevice(t, h)
	phone.get("/?token=s3cret", false)
	body := readJSON(t, phone.get("/api/setup", false))
	if body["libraryFolders"] != float64(1) || len(body["libraryPaths"].([]any)) != 0 {
		t.Errorf("a phone got %v folders named %v, want the count alone", body["libraryFolders"], body["libraryPaths"])
	}
}

func readJSON(t *testing.T, res *http.Response) map[string]any {
	t.Helper()
	var body map[string]any
	if err := json.NewDecoder(res.Body).Decode(&body); err != nil {
		t.Fatal(err)
	}
	return body
}
