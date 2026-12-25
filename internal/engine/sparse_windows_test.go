//go:build windows

package engine

import (
	"errors"
	"os"
	"path/filepath"
	"testing"

	"golang.org/x/sys/windows"
	"syscall"
	"unsafe"
	"yoru/internal/bt/metainfo"
	"yoru/internal/bt/storage"
)

func TestAFileTooBigForTheDriveSaysSo(t *testing.T) {
	path := filepath.Join(t.TempDir(), "film.mkv")
	f, err := os.OpenFile(path, os.O_CREATE|os.O_WRONLY, 0o644)
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	real := driveFormat
	t.Cleanup(func() { driveFormat = real })
	if real(f) == "" {
		t.Error("the drive's format can't be read from a file open for writing")
	}

	const piece, limit = 1 << 20, 4 << 30
	if err := windows.LockFileEx(windows.Handle(f.Fd()), windows.LOCKFILE_EXCLUSIVE_LOCK, 0, 0, 2, &windows.Overlapped{}); err != nil {
		t.Fatal(err)
	}
	info := &metainfo.Info{PieceLength: piece, Length: limit + piece, Name: "film.mkv", Pieces: make([]byte, 20*(limit/piece+1))}
	ft := &fileTorrent{base: filepath.Dir(path), info: info, pieces: storage.NewMapPieceCompletion(),
		files: []segment{{path: path, length: info.Length}}, sparse: map[string]bool{}}
	for _, c := range []struct {
		format string
		piece  int
		want   bool
	}{{"FAT32", limit / piece, true}, {"FAT32", 0, false}, {"NTFS", limit / piece, false}} {
		driveFormat = func(*os.File) string { return c.format }
		_, err := filePiece{ft, info.Piece(c.piece)}.WriteAt(make([]byte, 16), 0)
		if err == nil || errors.Is(err, errTooBig) != c.want {
			t.Errorf("%s, piece %d: %v", c.format, c.piece, err)
		}
	}
}

func TestTailWriteDoesNotFillTheFile(t *testing.T) {
	dir := t.TempDir()
	path := filepath.Join(dir, "ep.mkv")
	const length = 64 << 20
	info := &metainfo.Info{PieceLength: 1 << 20, Length: length, Name: "ep.mkv", Pieces: make([]byte, 20*64)}
	ft := &fileTorrent{base: dir, info: info, pieces: storage.NewMapPieceCompletion(), files: []segment{{path: path, length: length}}, sparse: map[string]bool{}}
	last := filePiece{ft, info.Piece(63)}
	if _, err := last.WriteAt(make([]byte, 1<<20), 0); err != nil {
		t.Fatal(err)
	}
	fi, err := os.Stat(path)
	if err != nil || fi.Size() != length {
		t.Fatalf("size = %d, %v", fi.Size(), err)
	}
	p, _ := windows.UTF16PtrFromString(path)
	var high uint32
	low, _, _ := syscall.NewLazyDLL("kernel32.dll").NewProc("GetCompressedFileSizeW").Call(uintptr(unsafe.Pointer(p)), uintptr(unsafe.Pointer(&high)))
	if onDisk := int64(high)<<32 | int64(uint32(low)); onDisk > 4<<20 {
		t.Fatalf("%d bytes on disk for a 1 MiB write at the tail", onDisk)
	}
}
