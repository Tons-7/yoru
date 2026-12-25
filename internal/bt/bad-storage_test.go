package bt

import (
	"context"
	"errors"
	"math/rand"
	"strings"
	"sync/atomic"

	"yoru/internal/bt/internal/testutil"
	"yoru/internal/bt/metainfo"
	"yoru/internal/bt/storage"
)

type badStorage struct{}

var _ storage.ClientImpl = badStorage{}

func (bs badStorage) OpenTorrent(
	context.Context,
	*metainfo.Info,
	metainfo.Hash,
) (storage.TorrentImpl, error) {
	reads := new(atomic.Int64)
	return storage.TorrentImpl{Piece: func(p metainfo.Piece) storage.PieceImpl {
		return badStoragePiece{p, reads}
	}}, nil
}

type badStoragePiece struct {
	p     metainfo.Piece
	reads *atomic.Int64
}

var _ storage.PieceImpl = badStoragePiece{}

func (p badStoragePiece) WriteAt(b []byte, off int64) (int, error) {
	return 0, nil
}

func (p badStoragePiece) Completion() storage.Completion {
	return storage.Completion{Complete: true, Ok: true}
}

func (p badStoragePiece) MarkComplete() error {
	return errors.New("psyyyyyyyche")
}

func (p badStoragePiece) MarkNotComplete() error {
	return errors.New("psyyyyyyyche")
}

func (p badStoragePiece) randomlyTruncatedDataString() string {
	return testutil.GreetingFileContents[:rand.Intn(14)]
}

func (p badStoragePiece) ReadAt(b []byte, off int64) (n int, err error) {
	data := testutil.GreetingFileContents
	if p.reads.Add(1)%3 != 0 {
		data = p.randomlyTruncatedDataString()
	}
	r := strings.NewReader(data)
	return r.ReadAt(b, off+p.p.Offset())
}
