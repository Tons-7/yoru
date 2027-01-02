package config

import (
	"os"
	"path/filepath"
	"testing"

	"github.com/BurntSushi/toml"
)

func TestAFolderThatCouldNotBeWrittenToBringsTheDataFoldersAlong(t *testing.T) {
	from, to, home := t.TempDir(), t.TempDir(), t.TempDir()
	t.Setenv("LOCALAPPDATA", home)
	was := writeProbe
	t.Cleanup(func() { writeProbe = was })
	writeProbe = func(string) error { return os.ErrPermission }
	if err := Carry(from, to); err != nil {
		t.Fatal(err)
	}
	var now Config
	if _, err := toml.DecodeFile(filepath.Join(to, "config.toml"), &now); err != nil {
		t.Fatal(err)
	}
	if now.CacheDir != filepath.Join(dataDir(), "cache") || now.BinDir != filepath.Join(dataDir(), "bin") {
		t.Errorf("episodes in %q, programs in %q", now.CacheDir, now.BinDir)
	}
}

func TestTheNewAppKeepsTheFoldersOfTheOldOne(t *testing.T) {
	elsewhere := t.TempDir()
	for name, c := range map[string]struct {
		text             string
		cache, bin, data func(from string) string
	}{
		"nothing was written": {"",
			func(from string) string { return filepath.Join(from, "cache") },
			func(from string) string { return filepath.Join(from, "bin") },
			func(string) string { return "" }},
		"folders beside it": {"cache_dir = \"shows\"\ndata_dir = 'mine'\ntls_cert = 'my.crt'\ntls_key = 'my.key'\nvlc_path = 'vlc'\n[torrent]\ncache_dir = 'untouched'\n",
			func(from string) string { return filepath.Join(from, "shows") },
			func(from string) string { return filepath.Join(from, "bin") },
			func(from string) string { return filepath.Join(from, "mine") }},
		"folders elsewhere": {"addr = \"127.0.0.1:5000\"\ncache_dir = '" + elsewhere + "'\n# bin_dir = 'x'\n",
			func(string) string { return elsewhere },
			func(from string) string { return filepath.Join(from, "bin") },
			func(string) string { return "" }},
	} {
		t.Run(name, func(t *testing.T) {
			from, to := t.TempDir(), filepath.Join(t.TempDir(), "Yoru")
			if c.text != "" {
				os.WriteFile(filepath.Join(from, "config.toml"), []byte(c.text), 0o600)
			}
			os.MkdirAll(to, 0o755)
			os.WriteFile(filepath.Join(to, "config.toml"), []byte("addr = 'x'"), 0o600)
			if err := Carry(from, to); err != nil {
				t.Fatal(err)
			}
			var now, was Config
			if _, err := toml.DecodeFile(filepath.Join(to, "config.toml"), &now); err != nil {
				t.Fatal(err)
			}
			toml.Decode(c.text, &was)
			if now.CacheDir != c.cache(from) || now.BinDir != c.bin(from) || now.Data != c.data(from) || now.Addr != was.Addr {
				t.Errorf("now %q %q %q %q", now.CacheDir, now.BinDir, now.Data, now.Addr)
			}
			was.root, now.root = from, to
			wasCert, wasKey := was.TLSFiles()
			if cert, key := now.TLSFiles(); cert != wasCert || key != wasKey || now.VLCPath() != was.VLCPath() {
				t.Errorf("now %q %q %q", cert, key, now.VLCPath())
			}
			if kept, _ := os.ReadFile(filepath.Join(to, "config.toml.before")); string(kept) != "addr = 'x'" {
				t.Errorf("the settings that were there are %q", kept)
			}
		})
	}
}
