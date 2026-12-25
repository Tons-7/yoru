package config

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestADataFolderUnderATableIsNotRewritten(t *testing.T) {
	dir := inTempDir(t)
	const body = "addr = \"127.0.0.1:4321\"\n\n[mal]\nclient_id = \"\"\ndata_dir = \"old\"\n"
	if err := os.WriteFile(filepath.Join(dir, "config.toml"), []byte(body), 0o600); err != nil {
		t.Fatal(err)
	}
	cfg, err := Load()
	if err != nil {
		t.Fatal(err)
	}
	if err := cfg.SetDataDir("data"); err != nil {
		t.Fatal(err)
	}
	if cfg, err = Load(); err != nil || cfg.DataDir() != filepath.Join(dir, "data") {
		t.Errorf("after the move Yoru uses %q, %v", cfg.DataDir(), err)
	}
}

func TestAMissingHistoryFolderIsNamed(t *testing.T) {
	dir := inTempDir(t)
	blocked := filepath.Join(dir, "drive")
	if err := os.WriteFile(blocked, nil, 0o600); err != nil {
		t.Fatal(err)
	}
	line := "data_dir = '" + filepath.Join(blocked, "history") + "'\n"
	if err := os.WriteFile(filepath.Join(dir, "config.toml"), []byte(line), 0o600); err != nil {
		t.Fatal(err)
	}
	_, err := Load()
	if err == nil || !strings.Contains(err.Error(), "data_dir") || !strings.Contains(err.Error(), "config.toml") {
		t.Errorf("err = %v, want it to name the folder and the setting", err)
	}
}

func TestFoldersThatRefuseWritesMoveToTheDataFolder(t *testing.T) {
	dir := inTempDir(t)
	if _, err := Load(); err != nil {
		t.Fatal(err)
	}
	was := writeProbe
	t.Cleanup(func() { writeProbe = was })
	writeProbe = func(at string) error {
		if within(filepath.Join(dir, "appdata"), at) {
			return was(at)
		}
		return os.ErrPermission
	}
	cfg, err := Load()
	if err != nil {
		t.Fatal(err)
	}
	if want := filepath.Join(dir, "appdata", Name, "cache"); cfg.CacheDir != want {
		t.Errorf("cache = %q, want %q", cfg.CacheDir, want)
	}
	if want := filepath.Join(dir, "appdata", Name, "bin"); cfg.BinDir != want {
		t.Errorf("bin = %q, want %q", cfg.BinDir, want)
	}
	if cfg.UnwrittenConfig() == nil {
		t.Error("the move is not reported")
	}

	bin := filepath.Join(dir, "bin")
	if err := os.MkdirAll(bin, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(bin, ExeName("ffmpeg")), []byte("x"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "config.toml"), []byte("cache_dir = \"store\"\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	if cfg, err = Load(); err != nil || cfg.CacheDir != filepath.Join(dir, "store") || cfg.BinDir != bin {
		t.Errorf("a chosen folder and an installed ffmpeg moved: %q, %q, %v", cfg.CacheDir, cfg.BinDir, err)
	}
}

func TestATildeIsTheHomeFolder(t *testing.T) {
	home := t.TempDir()
	t.Setenv("HOME", home)
	t.Setenv("USERPROFILE", home)
	for _, c := range []struct{ goos, dir, want string }{
		{"linux", "~/Yoru", filepath.Join(home, "Yoru")},
		{"darwin", "~", home},
		{"linux", "~friend/Yoru", "~friend/Yoru"},
		{"linux", "/data/~", "/data/~"},
		{"windows", "~/Yoru", "~/Yoru"},
	} {
		if got := expandHome(c.goos, c.dir); got != c.want {
			t.Errorf("%s: %s is %q, want %q", c.goos, c.dir, got, c.want)
		}
	}
}

func TestAnEpisodesFolderInOneDriveIsKnown(t *testing.T) {
	root := t.TempDir()
	for _, key := range []string{"OneDrive", "OneDriveConsumer", "OneDriveCommercial"} {
		t.Setenv(key, "")
	}
	inside := Config{CacheDir: filepath.Join(root, "OneDrive", "Desktop", "Yoru", "cache")}
	if inside.Synced() {
		t.Error("a PC without OneDrive reports a synced folder")
	}
	t.Setenv("OneDriveCommercial", filepath.Join(root, "OneDrive"))
	if !inside.Synced() {
		t.Error("a folder in OneDrive is not reported")
	}
	if (Config{CacheDir: filepath.Join(root, "Yoru", "cache")}).Synced() {
		t.Error("a folder beside OneDrive is reported")
	}
}
