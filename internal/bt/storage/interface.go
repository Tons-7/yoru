package storage

import (
	"context"
	"io"

	"yoru/internal/bt/metainfo"
)

type ClientImplCloser interface {
	ClientImpl
	Close() error
}

type ClientImpl interface {
	OpenTorrent(ctx context.Context, info *metainfo.Info, infoHash metainfo.Hash) (TorrentImpl, error)
}

type TorrentImpl struct {
	Piece func(p metainfo.Piece) PieceImpl
	Close func() error
}

type PieceImpl interface {
	io.ReaderAt
	io.WriterAt
	MarkComplete() error
	MarkNotComplete() error
	Completion() Completion
}

type Completion struct {
	Err      error
	Ok       bool
	Complete bool
}

type PieceReaderer interface {
	NewReader() (PieceReader, error)
}

type PieceReader interface {
	io.ReaderAt
	io.Closer
}
