package config

import (
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
)

func TestADataFolderBesideTheProgramMovesWithIt(t *testing.T) {
	dir := inTempDir(t)
	cfg, err := Load()
	if err != nil {
		t.Fatal(err)
	}
	if err := cfg.SetDataDir(filepath.Join(dir, "data")); err != nil {
		t.Fatal(err)
	}
	raw, _ := os.ReadFile(filepath.Join(dir, "config.toml"))
	if !strings.Contains(string(raw), `data_dir = "data"`) {
		t.Errorf("config.toml does not name the folder beside it:\n%s", raw)
	}

	moved := t.TempDir()
	if err := os.WriteFile(filepath.Join(moved, "config.toml"), raw, 0o600); err != nil {
		t.Fatal(err)
	}
	t.Setenv("YORU_ROOT", moved)
	if cfg, err = Load(); err != nil || cfg.DataDir() != filepath.Join(moved, "data") {
		t.Errorf("after the move Yoru uses %q, %v", cfg.DataDir(), err)
	}

	elsewhere := t.TempDir()
	if err := cfg.SetDataDir(elsewhere); err != nil {
		t.Fatal(err)
	}
	if cfg, err = Load(); err != nil || cfg.DataDir() != elsewhere {
		t.Errorf("a folder elsewhere became %q, %v", cfg.DataDir(), err)
	}
}

func TestAMissingEpisodesFolderIsNamed(t *testing.T) {
	dir := inTempDir(t)
	blocked := filepath.Join(dir, "drive")
	if err := os.WriteFile(blocked, nil, 0o600); err != nil {
		t.Fatal(err)
	}
	line := "cache_dir = '" + filepath.Join(blocked, "episodes") + "'\n"
	if err := os.WriteFile(filepath.Join(dir, "config.toml"), []byte(line), 0o600); err != nil {
		t.Fatal(err)
	}
	_, err := Load()
	if err == nil || !strings.Contains(err.Error(), "episodes folder") || !strings.Contains(err.Error(), "cache_dir") {
		t.Errorf("err = %v, want it to name the episodes folder and the setting", err)
	}
}

func TestTheDefaultDataFolderIsPrivate(t *testing.T) {
	if runtime.GOOS == "windows" {
		t.Skip("Windows keeps profile folders private itself")
	}
	inTempDir(t)
	if err := os.MkdirAll(DefaultDataDir(), 0o755); err != nil {
		t.Fatal(err)
	}
	cfg, err := Load()
	if err != nil {
		t.Fatal(err)
	}
	info, err := os.Stat(cfg.DataDir())
	if err != nil || info.Mode().Perm() != 0o700 {
		t.Errorf("mode %v, %v, want 0700", info.Mode().Perm(), err)
	}
}
