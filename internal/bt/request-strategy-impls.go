package bt

import (
	requestStrategy "yoru/internal/bt/internal/request-strategy"
	"yoru/internal/bt/metainfo"
)

type requestStrategyInput struct {
	t *Torrent
}

func (r requestStrategyInput) Torrent(_ metainfo.Hash) requestStrategy.Torrent {
	return requestStrategyTorrent{r.t}
}

func (r requestStrategyInput) MaxUnverifiedBytes() int64 {
	return r.t.cl.config.MaxUnverifiedBytes
}

var _ requestStrategy.Input = requestStrategyInput{}

type requestStrategyTorrent struct {
	t *Torrent
}

func (r requestStrategyTorrent) Piece(i int) requestStrategy.Piece {
	return requestStrategyPiece{r.t.piece(i)}
}

func (r requestStrategyTorrent) PieceLength() int64 {
	return r.t.info.PieceLength
}

var _ requestStrategy.Torrent = requestStrategyTorrent{}

type requestStrategyPiece struct {
	p *Piece
}

func (r requestStrategyPiece) CountUnverified() bool {
	return r.p.hashing || r.p.marking || r.p.queuedForHash()
}

func (r requestStrategyPiece) Request() bool {
	return r.p.effectivePriority() > PiecePriorityNone
}

func (r requestStrategyPiece) Available() bool {
	return r.p.availability() > 0
}

var _ requestStrategy.Piece = requestStrategyPiece{}
