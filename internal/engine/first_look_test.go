package engine

import (
	"os"
	"path/filepath"
	"testing"

	"yoru/internal/bt/metainfo"
	"yoru/internal/bt/storage"
)

func TestTheFirstLookAsksTheDriveOncePerFile(t *testing.T) {
	const pieces = 200
	info := &metainfo.Info{PieceLength: 4, Name: "Pack", Pieces: make([]byte, 20*pieces), Files: []metainfo.FileInfo{
		{Path: []string{"a.mkv"}, Length: 2 * pieces}, {Path: []string{"b.mkv"}, Length: 2 * pieces},
	}}
	asked := 0
	statFile = func(path string) (os.FileInfo, error) {
		asked++
		return os.Stat(path)
	}
	t.Cleanup(func() { statFile = os.Stat })

	look := func(dir string) (storage.TorrentImpl, []storage.Completion) {
		s := files{base: dir, pieces: storage.NewMapPieceCompletion(), names: newLayout(dir)}
		s.names.claim(metainfo.Hash{1}, "Pack")
		impl, err := s.OpenTorrent(t.Context(), info, metainfo.Hash{1})
		if err != nil {
			t.Fatal(err)
		}
		asked = 0
		var found []storage.Completion
		for i := range pieces {
			found = append(found, impl.Piece(info.Piece(i)).Completion())
		}
		return impl, found
	}

	_, found := look(t.TempDir())
	if asked > 2 {
		t.Errorf("%d looks at the drive for a release that isn't there, want 2", asked)
	}
	for i, c := range found {
		if !c.Ok || c.Complete {
			t.Fatalf("piece %d of a release that isn't there = %+v, want known incomplete", i, c)
		}
	}

	dir := t.TempDir()
	a, b := filepath.Join(dir, "Pack", "a.mkv"), filepath.Join(dir, "Pack", "b.mkv")
	os.MkdirAll(filepath.Dir(a), 0o755)
	os.WriteFile(a, make([]byte, pieces), 0o644)
	impl, found := look(dir)
	if asked > 3 {
		t.Errorf("%d looks at the drive for two files, want 3", asked)
	}
	for i, c := range found {
		if c.Ok != (i >= pieces/4) || c.Complete {
			t.Fatalf("piece %d with a quarter of the pack there = %+v", i, c)
		}
	}
	os.WriteFile(b, make([]byte, 2*pieces), 0o644)
	if c := impl.Piece(info.Piece(pieces - 1)).Completion(); c.Ok {
		t.Errorf("a file that came later = %+v, want unknown", c)
	}
}
