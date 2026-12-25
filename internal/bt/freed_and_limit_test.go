package bt

import (
	"bytes"
	"sync/atomic"
	"testing"
	"testing/synctest"
	"time"

	"github.com/go-quicktest/qt"
	"golang.org/x/time/rate"

	"yoru/internal/bt/metainfo"
	pp "yoru/internal/bt/peer_protocol"
	"yoru/internal/bt/storage"
)

type countedWrites struct {
	storage.PieceImpl
	started, finished *atomic.Int64
	held              chan struct{}
}

func (c countedWrites) WriteAt(b []byte, off int64) (int, error) {
	c.started.Add(1)
	<-c.held
	defer c.finished.Add(1)
	return c.PieceImpl.WriteAt(b, off)
}

func TestBlocksOfARemovedEpisodeAreNotWritten(t *testing.T) {
	cl, tor, pc := hostilePeer(t, true)
	var started, finished atomic.Int64
	held := make(chan struct{})
	open := tor.storage.TorrentImpl.Piece
	tor.storage.TorrentImpl.Piece = func(p metainfo.Piece) storage.PieceImpl {
		return countedWrites{open(p), &started, &finished, held}
	}
	receive := func(begin pp.Integer) {
		cl.lock()
		defer cl.unlock()
		pc.validReceiveChunks = map[RequestIndex]int{RequestIndex(begin / 2): 1}
		qt.Check(t, qt.IsNil(pc.receiveChunk(&pp.Message{Type: pp.Piece, Begin: begin, Piece: []byte("xx")})))
	}
	file := tor.Files()[0]
	file.SetPriority(PiecePriorityNormal)
	go receive(0)
	waitForCount(t, "writes begun", 1, started.Load)

	file.SetPriority(PiecePriorityNone)
	reset := make(chan int64, 1)
	go func() {
		tor.Piece(0).Reset()
		reset <- finished.Load()
	}()
	time.Sleep(20 * time.Millisecond)
	close(held)
	qt.Check(t, qt.Equals(<-reset, 1), qt.Commentf("the file was let go while a block was still being written"))

	receive(2)
	qt.Check(t, qt.Equals(started.Load(), 1), qt.Commentf("a late block brought the removed file back"))

	file.SetPriority(PiecePriorityNormal)
	receive(2)
	qt.Check(t, qt.Equals(started.Load(), 2), qt.Commentf("a block of an episode that is wanted again was thrown away"))
	file.SetPriority(PiecePriorityNone)
	receive(0)
	qt.Check(t, qt.Equals(started.Load(), 3), qt.Commentf("only a removed episode throws its blocks away"))
}

func TestAHigherSpeedLimitHelpsPeersAlreadyWaiting(t *testing.T) {
	for _, c := range []struct {
		raised rate.Limit
		took   time.Duration
	}{
		{1000, 10 * time.Second},
		{500, 10 * time.Second},
		{9000, 2 * time.Second},
		{rate.Inf, time.Second},
	} {
		synctest.Test(t, func(t *testing.T) {
			l := rate.NewLimiter(1000, 10_000)
			l.AllowN(time.Now(), 10_000)
			start := time.Now()
			time.AfterFunc(time.Second-time.Millisecond, func() { l.SetLimit(c.raised) })
			n, err := newRateLimitedReader(bytes.NewReader(make([]byte, 10_000)), l).Read(make([]byte, 10_000))
			qt.Assert(t, qt.IsNil(err))
			qt.Assert(t, qt.Equals(n, 10_000))
			qt.Check(t, qt.Equals(time.Since(start), c.took), qt.Commentf("limit %v", c.raised))
		})
	}
}
