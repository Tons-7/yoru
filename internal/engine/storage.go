package engine

import (
	"context"
	"errors"
	"io"
	"io/fs"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"sync/atomic"

	"yoru/internal/bt/metainfo"
	"yoru/internal/bt/storage"
)

type files struct {
	base     string
	pieces   storage.PieceCompletion
	names    *layout
	vanished func(hash metainfo.Hash, first, last int)
	away     *atomic.Bool
	unmarked *atomic.Bool
}

func (s files) OpenTorrent(_ context.Context, info *metainfo.Info, hash metainfo.Hash) (storage.TorrentImpl, error) {
	t := &fileTorrent{base: s.base, info: info, hash: hash, pieces: s.pieces, sparse: map[string]bool{}, vanished: s.vanished, away: s.away, unmarked: s.unmarked}
	if err := t.lay(s.names.pick(info.BestName(), hash, t.placeTaken)); err != nil {
		return storage.TorrentImpl{}, err
	}
	return storage.TorrentImpl{
		Piece: func(p metainfo.Piece) storage.PieceImpl { return filePiece{t, p} },
		Close: func() error { t.closed.Store(true); return nil },
	}, nil
}

func (t *fileTorrent) lay(top string) error {
	t.files = nil
	parts := packParts(t.info)
	for fi := range t.info.UpvertedFilesIter() {
		path := filepath.Join(filepath.Clean(t.base), top)
		if t.info.IsDir() {
			path = filepath.Join(append([]string{path}, parts[pathKey(fi.BestPath())]...)...)
		}
		if !inTorrent(t.base, top, t.info.IsDir(), path) {
			return errors.New("file path escapes the torrent's folder")
		}
		t.files = append(t.files, segment{
			path: path, offset: fi.TorrentOffset, length: fi.Length,
			padding: strings.Contains(fi.Attr, "p"),
		})
	}
	return nil
}

var (
	errStorageClosed = errors.New("torrent storage closed")
	errTooBig        = errors.New("this file is too big for the drive's format. A FAT32 drive holds files up to 4 GB")
)

type segment struct {
	path           string
	offset, length int64
	padding        bool
}

type fileTorrent struct {
	base     string
	info     *metainfo.Info
	hash     metainfo.Hash
	pieces   storage.PieceCompletion
	files    []segment
	mu       sync.Mutex
	looked   int
	sizes    map[string]int64
	sparse   map[string]bool
	closed   atomic.Bool
	vanished func(hash metainfo.Hash, first, last int)
	away     *atomic.Bool
	unmarked *atomic.Bool
	marking  sync.Mutex
}

func (t *fileTorrent) each(off, n int64, f func(s segment, fileOff, bufOff, length int64) error) error {
	end := off + n
	for _, s := range t.files {
		lo, hi := max(off, s.offset), min(end, s.offset+s.length)
		if lo >= hi {
			continue
		}
		if err := f(s, lo-s.offset, lo-off, hi-lo); err != nil {
			return err
		}
	}
	return nil
}

type filePiece struct {
	t *fileTorrent
	p metainfo.Piece
}

func (fp filePiece) key() metainfo.PieceKey {
	return metainfo.PieceKey{InfoHash: fp.t.hash, Index: fp.p.Index()}
}

func (fp filePiece) ReadAt(b []byte, off int64) (int, error) {
	base := fp.p.Offset() + off
	err := fp.t.each(base, int64(len(b)), func(s segment, fileOff, bufOff, n int64) error {
		dst := b[bufOff : bufOff+n]
		if s.padding {
			clear(dst)
			return nil
		}
		f, err := os.Open(s.path)
		if err != nil {
			return err
		}
		defer f.Close()
		_, err = f.ReadAt(dst, fileOff)
		if errors.Is(err, io.EOF) {
			return io.ErrUnexpectedEOF
		}
		return err
	})
	if err != nil {
		return 0, err
	}
	return len(b), nil
}

func (fp filePiece) WriteTo(w io.Writer) (int64, error) {
	var total int64
	err := fp.t.each(fp.p.Offset(), fp.p.Length(), func(s segment, fileOff, _, n int64) error {
		if s.padding {
			c, err := io.CopyN(w, zeros{}, n)
			total += c
			return err
		}
		f, err := os.Open(s.path)
		if err != nil {
			return err
		}
		defer f.Close()
		c, err := io.Copy(w, io.NewSectionReader(f, fileOff, n))
		total += c
		if err == nil && c < n {
			err = io.ErrUnexpectedEOF
		}
		return err
	})
	return total, err
}

type zeros struct{}

func (zeros) Read(b []byte) (int, error) {
	clear(b)
	return len(b), nil
}

func (fp filePiece) WriteAt(b []byte, off int64) (int, error) {
	base := fp.p.Offset() + off
	err := fp.t.each(base, int64(len(b)), func(s segment, fileOff, bufOff, n int64) error {
		if s.padding {
			return nil
		}
		if fp.t.closed.Load() {
			return errStorageClosed
		}
		f, err := os.OpenFile(s.path, os.O_WRONLY, 0)
		created := false
		if errors.Is(err, fs.ErrNotExist) && fp.t.baseThere() {
			created = true
			f, err = os.OpenFile(s.path, os.O_CREATE|os.O_WRONLY, 0o644)
			if errors.Is(err, fs.ErrNotExist) {
				if err = os.MkdirAll(filepath.Dir(s.path), 0o755); err == nil {
					f, err = os.OpenFile(s.path, os.O_CREATE|os.O_WRONLY, 0o644)
				}
			}
		}
		if err != nil {
			return err
		}
		if created && fp.t.closed.Load() {
			f.Close()
			os.Remove(s.path)
			return errStorageClosed
		}
		if created {
			fp.t.forgetLost(s)
		}
		fp.t.mu.Lock()
		first := created || !fp.t.sparse[s.path]
		fp.t.sparse[s.path] = true
		fp.t.mu.Unlock()
		if first {
			markSparse(f)
		}
		_, werr := f.WriteAt(b[bufOff:bufOff+n], fileOff)
		if werr != nil && tooBig(f, fileOff+n, werr) {
			werr = errTooBig
		}
		if cerr := f.Close(); werr == nil {
			werr = cerr
		}
		return werr
	})
	if err != nil {
		return 0, err
	}
	return len(b), nil
}

func (fp filePiece) MarkComplete() error {
	fp.t.marking.Lock()
	defer fp.t.marking.Unlock()
	err := fp.t.each(fp.p.Offset(), fp.p.Length(), func(s segment, _, _, _ int64) error {
		fp.t.mu.Lock()
		written := fp.t.sparse[s.path]
		fp.t.mu.Unlock()
		if !written || !fp.t.restComplete(s, fp.p.Index()) {
			return nil
		}
		return syncFile(s.path)
	})
	if err == nil {
		err = fp.t.pieces.Set(fp.key(), true)
	}
	if err != nil && fp.t.unmarked != nil && !fp.t.closed.Load() {
		fp.t.unmarked.Store(true)
	}
	return err
}

func (fp filePiece) MarkNotComplete() error { return fp.t.pieces.Set(fp.key(), false) }

func (t *fileTorrent) restComplete(s segment, index int) bool {
	first, last := int(s.offset/t.info.PieceLength), int((s.offset+s.length-1)/t.info.PieceLength)
	for i := last; i >= first; i-- {
		if i == index {
			continue
		}
		if c, err := t.pieces.Get(metainfo.PieceKey{InfoHash: t.hash, Index: i}); err != nil || !c.Ok || !c.Complete {
			return false
		}
	}
	return true
}

var syncFile = func(path string) error {
	f, err := os.OpenFile(path, os.O_WRONLY, 0)
	if err != nil {
		return err
	}
	err = f.Sync()
	return errors.Join(err, f.Close())
}

func (fp filePiece) Completion() storage.Completion {
	size := fp.t.sizeFor(fp.p.Index())
	c, err := fp.t.pieces.Get(fp.key())
	if err != nil || (c.Ok && !c.Complete) {
		return c
	}
	if !fp.onDisk(size) {
		if c.Ok && c.Complete {
			if fp.t.away != nil && !fp.t.baseThere() {
				fp.t.away.Store(true)
			}
			fp.forgetVanished()
		}
		return storage.Completion{Ok: true, Complete: false}
	}
	return c
}

func (fp filePiece) forgetVanished() {
	pieceLen := fp.t.info.PieceLength
	fp.t.each(fp.p.Offset(), fp.p.Length(), func(s segment, _, _, _ int64) error {
		if s.padding || s.length == 0 {
			return nil
		}
		var size int64
		st, err := os.Stat(s.path)
		switch {
		case err == nil && st.Size() >= s.length:
			return nil
		case err == nil:
			size = st.Size()
		case !errors.Is(err, fs.ErrNotExist) || !fp.t.baseThere():
			return nil
		}
		first, last := int((s.offset+size)/pieceLen), int((s.offset+s.length-1)/pieceLen)
		for i := first; i <= last; i++ {
			fp.t.pieces.Set(metainfo.PieceKey{InfoHash: fp.t.hash, Index: i}, false)
		}
		if err != nil {
			fp.t.mu.Lock()
			delete(fp.t.sparse, s.path)
			fp.t.mu.Unlock()
		}
		if fp.t.vanished != nil {
			go fp.t.vanished(fp.t.hash, first, last)
		}
		return nil
	})
}

func (t *fileTorrent) forgetLost(s segment) {
	first, last := int(s.offset/t.info.PieceLength), int((s.offset+s.length-1)/t.info.PieceLength)
	lost := false
	for i := first; i <= last && !lost; i++ {
		c, err := t.pieces.Get(metainfo.PieceKey{InfoHash: t.hash, Index: i})
		lost = err == nil && c.Ok && c.Complete
	}
	if !lost {
		return
	}
	for i := first; i <= last; i++ {
		t.pieces.Set(metainfo.PieceKey{InfoHash: t.hash, Index: i}, false)
	}
	if t.vanished != nil {
		go t.vanished(t.hash, first, last)
	}
}

func (t *fileTorrent) baseThere() bool {
	_, err := os.Stat(t.base)
	return err == nil
}

var statFile = os.Stat

func sizeNow(path string) int64 {
	st, err := statFile(path)
	if err != nil {
		return -1
	}
	return st.Size()
}

func (t *fileTorrent) sizeFor(index int) func(string) int64 {
	t.mu.Lock()
	defer t.mu.Unlock()
	if index != t.looked {
		return sizeNow
	}
	if t.looked == 0 {
		t.sizes = map[string]int64{}
	}
	sizes := t.sizes
	t.looked++
	if t.looked == t.info.NumPieces() {
		t.sizes = nil
	}
	return func(path string) int64 {
		dir := filepath.Dir(path)
		if sizes[dir] < 0 {
			return -1
		}
		size, known := sizes[path]
		if !known {
			size = sizeNow(path)
			sizes[path] = size
			if size < 0 && sizeNow(dir) < 0 {
				sizes[dir] = -1
			}
		}
		return size
	}
}

func (fp filePiece) onDisk(size func(string) int64) bool {
	ok := true
	fp.t.each(fp.p.Offset(), fp.p.Length(), func(s segment, fileOff, _, n int64) error {
		if s.padding {
			return nil
		}
		if size(s.path) < fileOff+n {
			ok = false
		}
		return nil
	})
	return ok
}
