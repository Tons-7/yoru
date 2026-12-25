package bt

import (
	"fmt"
	"net"
	"strings"
	"testing"

	"github.com/go-quicktest/qt"

	"yoru/internal/bt/bencode"
	"yoru/internal/bt/metainfo"
	pp "yoru/internal/bt/peer_protocol"
)

func threePieceInfo(t *testing.T) []byte {
	b, err := bencode.Marshal(metainfo.Info{
		Name: "pack", PieceLength: 1 << 14, Length: 2000 << 14, Pieces: make([]byte, 2000*20),
	})
	qt.Assert(t, qt.IsNil(err))
	qt.Assert(t, qt.Equals(metadataPieceCount(len(b)), 3))
	return b
}

type metadataPeer struct {
	*PeerConn
	t    *testing.T
	info []byte
}

func magnetPeers(t *testing.T, info []byte) (*Client, *Torrent, func(ip byte) metadataPeer) {
	cl := newTestingClient(t)
	cl.config.DisablePEX = true
	tor, _ := cl.AddTorrentOpt(AddTorrentOpts{InfoHash: metainfo.HashBytes(info), Storage: badStorage{}})
	return cl, tor, func(ip byte) metadataPeer {
		pc := cl.newConnection(nil, newConnectionOpts{
			network: "test", remoteAddr: &net.TCPAddr{IP: net.IPv4(192, 0, 2, ip), Port: 6881},
		})
		pc.setTorrent(tor)
		pc.initMessageWriter()
		pc.addBuiltinLtepProtocols()
		tor.conns[pc] = struct{}{}
		return metadataPeer{pc, t, info}
	}
}

func (p metadataPeer) announce(size int) error {
	return p.onReadExtendedMsg(pp.HandshakeExtendedID, fmt.Appendf(nil, "d1:md11:ut_metadatai3ee13:metadata_sizei%dee", size))
}

func (p metadataPeer) banned() bool { return p.t != nil && p.cl.badPeerAddr(p.RemoteAddr) }

func (p metadataPeer) send(piece int) error {
	start := piece << 14
	data := p.info[start:min(len(p.info), start+1<<14)]
	return p.cl.gotMetadataExtensionMsg(append(fmt.Appendf(nil, "d8:msg_typei1e5:piecei%de10:total_sizei%dee", piece, len(p.info)), data...), p.Torrent(), p.PeerConn)
}

func TestAWrongMetadataSizeOnlyHurtsThePeerThatSentIt(t *testing.T) {
	info := threePieceInfo(t)
	for _, wrong := range []int{100, 2 << 14, 5 << 14} {
		for _, liarFirst := range []bool{true, false} {
			t.Run(fmt.Sprintf("%d liar first %v", wrong, liarFirst), func(t *testing.T) {
				cl, tor, connect := magnetPeers(t, info)
				cl.lock()
				defer cl.unlock()
				liar, honest := connect(1), connect(2)
				if liarFirst {
					qt.Assert(t, qt.IsNil(liar.announce(wrong)))
				}
				qt.Assert(t, qt.IsNil(honest.announce(len(info))))
				if !liarFirst {
					qt.Assert(t, qt.IsNil(honest.send(0)))
					qt.Assert(t, qt.IsNil(liar.announce(wrong)))
				}
				for piece := range 3 {
					qt.Check(t, qt.IsNil(honest.send(piece)))
				}
				qt.Check(t, qt.IsTrue(tor.haveInfo()))
				qt.Check(t, qt.IsFalse(honest.banned()))
			})
		}
	}
}

func TestAPeerWithBadMetadataIsBannedAndTheOthersAreKept(t *testing.T) {
	info := threePieceInfo(t)
	cl, tor, connect := magnetPeers(t, info)
	cl.lock()
	defer cl.unlock()
	liar, honest := connect(1), connect(2)
	liar.info = []byte(strings.Repeat("x", len(info)))
	qt.Assert(t, qt.IsNil(liar.announce(len(info))))
	qt.Assert(t, qt.IsNil(honest.announce(len(info))))
	qt.Assert(t, qt.IsNil(liar.send(0)))
	qt.Assert(t, qt.IsNil(honest.send(1)))
	qt.Check(t, qt.IsNil(honest.send(2)))
	qt.Check(t, qt.IsTrue(tor.metadataApart))
	for piece := range 3 {
		err := liar.send(piece)
		qt.Check(t, qt.Equals(err != nil, piece == 2))
	}
	qt.Check(t, qt.IsTrue(liar.banned()))
	for piece := range 3 {
		qt.Check(t, qt.IsNil(honest.send(piece)))
	}
	qt.Check(t, qt.IsTrue(tor.haveInfo()))
	qt.Check(t, qt.IsFalse(honest.banned()))
}

func TestAWholeFileListIsServedAtOnce(t *testing.T) {
	info := threePieceInfo(t)
	cl, tor, connect := magnetPeers(t, info)
	cl.lock()
	defer cl.unlock()
	qt.Assert(t, qt.IsNil(tor.setInfoBytesLocked(info)))
	friend := connect(1)
	qt.Assert(t, qt.IsNil(friend.announce(len(info))))
	ask := func(piece int) (written int) {
		had := friend.messageWriter.writeBuffer.Len()
		qt.Assert(t, qt.IsNil(cl.gotMetadataExtensionMsg(fmt.Appendf(nil, "d8:msg_typei0e5:piecei%dee", piece), tor, friend.PeerConn)))
		return friend.messageWriter.writeBuffer.Len() - had
	}
	for range 2 {
		for piece := range 3 {
			qt.Check(t, qt.IsTrue(ask(piece) >= tor.metadataPieceSize(piece)))
		}
	}
	qt.Check(t, qt.IsTrue(friend.messageWriter.backedUp()))
	qt.Check(t, qt.IsTrue(ask(0) < 200))
}
