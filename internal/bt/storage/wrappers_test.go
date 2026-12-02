package storage

import (
	"io"
	"os"
	"path/filepath"
	"testing"

	"yoru/internal/bt/metainfo"
)

type shortPiece struct {
	PieceImpl
	data       []byte
	incomplete int
	wrote      int
}

func (p *shortPiece) ReadAt(b []byte, off int64) (int, error) {
	if off >= int64(len(p.data)) {
		return 0, io.EOF
	}
	n := copy(b, p.data[off:])
	if n < len(b) {
		return n, io.EOF
	}
	return n, nil
}

func (p *shortPiece) WriteAt(b []byte, off int64) (int, error) {
	p.wrote += len(b)
	return len(b), nil
}

func (p *shortPiece) MarkNotComplete() error {
	p.incomplete++
	return nil
}

func TestPieceWrapperBounds(t *testing.T) {
	info := metainfo.Info{PieceLength: 10, Length: 10, Pieces: make([]byte, 20)}
	impl := &shortPiece{data: []byte("12345")}
	p := Piece{PieceImpl: impl, mip: info.Piece(0)}

	for _, c := range []struct {
		n   int
		off int64
		ok  bool
	}{{10, 0, true}, {3, 7, true}, {4, 7, false}, {11, 0, false}, {1, -1, false}} {
		before := impl.wrote
		_, err := p.WriteAt(make([]byte, c.n), c.off)
		if (err == nil) != c.ok {
			t.Errorf("writing %d at %d: %v", c.n, c.off, err)
		}
		if !c.ok && impl.wrote != before {
			t.Errorf("a refused write of %d at %d reached the storage", c.n, c.off)
		}
	}

	b := make([]byte, 10)
	if n, err := p.ReadAt(b, 0); n != 5 || err != io.EOF || impl.incomplete != 1 {
		t.Errorf("short read gave %d, %v and marked it incomplete %d times; want 5, EOF, once", n, err, impl.incomplete)
	}
	if _, err := p.ReadAt(b, 10); err != io.EOF {
		t.Errorf("reading past the end: %v", err)
	}
	if _, err := p.ReadAt(b, -1); err != os.ErrInvalid {
		t.Errorf("reading before the start: %v", err)
	}
}

func TestZeroLengthEntryNeverEmptiesAnExistingFile(t *testing.T) {
	path := filepath.Join(t.TempDir(), "episode.mkv")
	if err := os.WriteFile(path, []byte("someone's episode"), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := CreateNativeZeroLengthFile(path); err != nil {
		t.Fatal(err)
	}
	if b, _ := os.ReadFile(path); string(b) != "someone's episode" {
		t.Fatalf("the file now holds %q", b)
	}
}

func TestMapCompletionRangeOfAnUnknownTorrent(t *testing.T) {
	n := 0
	pc := NewMapPieceCompletion().(*mapPieceCompletion)
	for c := range pc.GetRange(metainfo.Hash{1}, 2, 5) {
		if c.Ok {
			t.Error("an unknown torrent's piece reads as known")
		}
		n++
	}
	if n != 3 {
		t.Fatalf("got %d pieces, want 3", n)
	}
}
