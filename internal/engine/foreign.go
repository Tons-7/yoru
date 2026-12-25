package engine

import (
	"bytes"
	"crypto/sha1"
	"os"
	"path/filepath"

	"yoru/internal/bt/metainfo"
)

const pieceSamples = 8

func (t *fileTorrent) placeTaken(top string) bool {
	st, err := os.Stat(filepath.Join(t.base, top))
	if err != nil {
		return false
	}
	if st.IsDir() != t.info.IsDir() {
		return true
	}
	if t.lay(top) != nil {
		return false
	}
	for _, s := range t.files {
		if s.padding || s.length == 0 {
			continue
		}
		st, err := os.Stat(s.path)
		if err != nil || !st.IsDir() && st.Size() == 0 {
			continue
		}
		if st.IsDir() || !t.recognises(s) {
			return true
		}
	}
	return false
}

func (t *fileTorrent) recognises(s segment) bool {
	first, last := int(s.offset/t.info.PieceLength), int((s.offset+s.length-1)/t.info.PieceLength)
	for i := first; i <= last; i++ {
		if c, err := t.pieces.Get(metainfo.PieceKey{InfoHash: t.hash, Index: i}); err == nil && c.Ok && c.Complete {
			return true
		}
	}
	for i := first; i < last; i += max(1, (last-first)/(pieceSamples-1)) {
		if t.matches(i) {
			return true
		}
	}
	return t.matches(last)
}

func (t *fileTorrent) matches(index int) bool {
	at := index * sha1.Size
	if len(t.info.Pieces) < at+sha1.Size {
		return false
	}
	p := t.info.Piece(index)
	buf := make([]byte, p.V1Length())
	if _, err := (filePiece{t, p}).ReadAt(buf, 0); err != nil {
		return false
	}
	sum := sha1.Sum(buf)
	return bytes.Equal(sum[:], t.info.Pieces[at:at+sha1.Size])
}
