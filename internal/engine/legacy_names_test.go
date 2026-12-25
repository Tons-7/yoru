package engine

import (
	"os"
	"path/filepath"
	"runtime"
	"testing"

	"yoru/internal/bt/hybridtest"
	"yoru/internal/bt/metainfo"
)

func TestLegacyMoveLeavesTheCaseTwinAlone(t *testing.T) {
	if runtime.GOOS != "windows" && runtime.GOOS != "darwin" {
		t.Skip("names differing only in case are two files here")
	}
	f := newFixture(t)
	if err := f.engine.Ensure(ctx(t)); err != nil {
		t.Fatal(err)
	}
	info := metainfo.Info{Name: "Pack", PieceLength: 64 << 10, Pieces: make([]byte, 20), Files: []metainfo.FileInfo{
		{Path: []string{"Fonts", "ARIAL.TTF"}, Length: 5}, {Path: []string{"Fonts", "arial.ttf"}, Length: 6},
	}}
	tt, err := f.engine.cl.AddTorrent(hybridtest.MetaInfo(info, nil))
	if err != nil {
		t.Fatal(err)
	}
	first := f.engine.names.filePath(tt, tt.Files()[0])
	os.MkdirAll(filepath.Dir(first), 0o755)
	os.WriteFile(first, []byte("first"), 0o644)
	f.engine.migrateLegacyNames(tt)
	if body, err := os.ReadFile(first); err != nil || string(body) != "first" {
		t.Errorf("the first font was moved to its case twin's name: %q, %v", body, err)
	}
}

func TestLegacyNamesMove(t *testing.T) {
	cache := t.TempDir()
	best := "[G] Show. "
	if runtime.GOOS == "windows" {
		best = "[G] Re:Zero - 01.mkv"
	}
	top := safeName(best)
	if got := legacyPath(cache, top, best, false, nil); got != filepath.Join(cache, best) {
		t.Fatalf("legacy path %q, want the torrent's own name", got)
	}
	if got := legacyPath(cache, "Show [abcd1234]", "Show", false, nil); got != filepath.Join(cache, "Show [abcd1234]") {
		t.Errorf("a tagged top kept from the session moved: %q", got)
	}
	if runtime.GOOS != "windows" {
		return
	}

	old := filepath.Join(cache, best)
	other := filepath.Join(cache, "[G] Re:Zero - 02.mkv")
	for _, p := range []string{old, other} {
		if err := os.WriteFile(p, []byte("episode data"), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	now := filepath.Join(cache, top)
	if err := moveFile(old, now); err != nil {
		t.Fatal(err)
	}
	if body, err := os.ReadFile(now); err != nil || string(body) != "episode data" {
		t.Fatalf("moved file: %q, %v", body, err)
	}
	if _, err := os.Stat(old); err == nil {
		t.Error("the hidden stream is still there")
	}
	if body, err := os.ReadFile(other); err != nil || string(body) != "episode data" {
		t.Errorf("another episode's stream in the same host went too: %q, %v", body, err)
	}
}
