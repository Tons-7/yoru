package bt

import (
	"bytes"
	"fmt"
	"math"
	"net"
	"net/netip"
	"os"
	"testing"
	"weak"

	"github.com/go-quicktest/qt"

	"yoru/internal/bt/bencode"
	"yoru/internal/bt/internal/testutil"
	pp "yoru/internal/bt/peer_protocol"
	utHolepunch "yoru/internal/bt/peer_protocol/ut-holepunch"
	"yoru/internal/bt/storage"
)

func hostilePeer(t *testing.T, withInfo bool) (*Client, *Torrent, *PeerConn) {
	cl := newTestingClient(t)
	var tor *Torrent
	if withInfo {
		dir, mi := testutil.GreetingTestTorrent()
		t.Cleanup(func() { os.RemoveAll(dir) })
		tor = cl.newTorrent(mi.HashInfoBytes(), storage.NewFileWithCompletion(t.TempDir(), storage.NewMapPieceCompletion()))
		tor.setChunkSize(2)
		cl.lock()
		qt.Assert(t, qt.IsNil(tor.setInfoBytesLocked(mi.InfoBytes)))
		cl.unlock()
	} else {
		tor = cl.newTorrentForTesting()
	}
	pc := cl.newConnection(nil, newConnectionOpts{network: "test"})
	pc.setTorrent(tor)
	pc.initMessageWriter()
	return cl, tor, pc
}

func TestHostilePeerMessagesAreErrorsNotPanics(t *testing.T) {
	for _, withInfo := range []bool{false, true} {
		cl, tor, pc := hostilePeer(t, withInfo)
		cl.lock()
		hashes := pp.Message{Type: pp.Hashes, Index: math.MaxUint32, Length: 1, Hashes: [][32]byte{{}}}
		qt.Check(t, qt.IsNotNil(pc.onReadHashes(&hashes)))
		req := pp.Message{Type: pp.HashRequest, Index: math.MaxUint32, Length: 512}
		qt.Check(t, qt.IsNotNil(pc.onHashRequest(&req)))
		qt.Check(t, qt.IsNotNil(cl.gotMetadataExtensionMsg([]byte("d8:msg_typei1e5:piecei-1ee"), tor, pc)))
		for _, payload := range []string{"d8:msg_typei0e5:piecei-1ee", "d8:msg_typei0e5:piecei99ee"} {
			qt.Check(t, qt.IsNil(cl.gotMetadataExtensionMsg([]byte(payload), tor, pc)))
		}
		cl.unlock()
	}
}

func TestMetadataSizeFromPeerIsBounded(t *testing.T) {
	_, tor, _ := hostilePeer(t, false)
	for _, size := range []int{-1, -4294966296, 1<<32 + 1000, int(maxMetadataSize) + 1} {
		qt.Check(t, qt.IsNotNil(tor.setMetadataSize(size)), qt.Commentf("size %d", size))
	}
	qt.Check(t, qt.HasLen(tor.metadataBytes, 0))
	qt.Assert(t, qt.IsNil(tor.setMetadataSize(1000)))
	qt.Check(t, qt.HasLen(tor.metadataBytes, 1000))
}

func extendedPayload(names int, prefix string) []byte {
	m := map[string]int{"ut_metadata": 3}
	for i := range names {
		m[fmt.Sprintf("%s%d", prefix, i)] = i%200 + 1
	}
	return bencode.MustMarshal(map[string]any{"m": m})
}

func TestMadeUpExtensionNamesAreNotKeptForever(t *testing.T) {
	cl, _, pc := hostilePeer(t, true)
	cl.config.DisablePEX = true
	cl.lock()
	defer cl.unlock()
	for round := range 5 {
		qt.Assert(t, qt.IsNil(pc.onReadExtendedMsg(pp.HandshakeExtendedID, extendedPayload(1000, fmt.Sprintf("r%d_", round)))))
	}
	qt.Check(t, qt.HasLen(pc.PeerExtensionIDs, maxPeerExtensions))
	qt.Assert(t, qt.IsNil(pc.onReadExtendedMsg(pp.HandshakeExtendedID, []byte("d1:md11:ut_metadatai0eee"))))
	if id, ok := pc.PeerExtensionIDs[pp.ExtensionNameMetadata]; ok {
		qt.Check(t, qt.Equals(id, 0))
	}
}

func TestAPieceYoruNoLongerHasIsRefused(t *testing.T) {
	cl, _, pc := hostilePeer(t, true)
	cl.lock()
	defer cl.unlock()
	pc.choking = false
	r := Request{Index: 0, ChunkSpec: ChunkSpec{Begin: 0, Length: 2}}
	qt.Check(t, qt.IsNotNil(pc.onReadRequest(r, false)))
	pc.sentHaves.Add(0)
	qt.Check(t, qt.IsNil(pc.onReadRequest(r, false)))
	qt.Check(t, qt.Equals(pc.messageWriter.writeBuffer.Len(), 0))
	pc.PeerExtensionBytes.SetBit(pp.ExtensionBitFast, true)
	qt.Check(t, qt.IsNil(pc.onReadRequest(r, false)))
	qt.Check(t, qt.DeepEquals(pc.messageWriter.writeBuffer.Bytes(), r.ToMsg(pp.Reject).MustMarshalBinary()))
	qt.Check(t, qt.Equals(pc.numPeerRequests(), 0))
}

func TestAPeerThatNeverReadsItsRefusalsIsDropped(t *testing.T) {
	cl, _, pc := hostilePeer(t, true)
	pc.PeerExtensionBytes.SetBit(pp.ExtensionBitFast, true)
	requests := bytes.Repeat(pp.Message{Type: pp.Request, Length: 2}.MustMarshalBinary(), 200_000)
	pc.r = bytes.NewReader(requests)
	cl.lock()
	defer cl.unlock()
	err := pc.mainReadLoop()
	qt.Check(t, qt.ErrorMatches(err, "peer does not read our replies"))
	qt.Check(t, qt.IsTrue(pc.messageWriter.writeBuffer.Len() < 2*maxUnsentRepliesBytes))
}

func TestHolepunchFromPeerThatNeverAdvertisedIt(t *testing.T) {
	cl, _, pc := hostilePeer(t, true)
	msg := utHolepunch.Msg{MsgType: utHolepunch.Rendezvous, AddrPort: netip.MustParseAddrPort("192.0.2.1:6881")}
	payload, err := msg.MarshalBinary()
	qt.Assert(t, qt.IsNil(err))
	cl.lock()
	defer cl.unlock()
	pc.LocalLtepProtocolMap = &cl.defaultLocalLtepProtocolMap
	for i, name := range pc.LocalLtepProtocolMap.Index {
		if name == utHolepunch.ExtensionName {
			qt.Check(t, qt.IsNotNil(pc.onReadExtendedMsg(pp.ExtensionNumber(i)+1, payload)))
			return
		}
	}
	t.Fatal("ut_holepunch is not in the local extension map")
}

func TestRejectOfARequestNeverMade(t *testing.T) {
	_, tor, pc := hostilePeer(t, true)
	tor.cl.lock()
	defer tor.cl.unlock()
	for _, r := range []Request{
		{Index: math.MaxUint32, ChunkSpec: ChunkSpec{Begin: 0, Length: 2}},
		{Index: 0, ChunkSpec: ChunkSpec{Begin: 1, Length: 2}},
		{Index: 0, ChunkSpec: ChunkSpec{Begin: math.MaxUint32, Length: 2}},
	} {
		qt.Check(t, qt.IsNotNil(tor.checkValidReceiveChunk(r)), qt.Commentf("%+v", r))
	}
	pc.requestState.Requests.Add(0)
	pc.validReceiveChunks = map[RequestIndex]int{0: 1}
	tor.requestState[0] = requestState{peer: weak.Make(pc)}
	qt.Check(t, qt.IsFalse(pc.remoteRejectedRequest(1)))
	qt.Check(t, qt.IsTrue(pc.requestState.Requests.Contains(0)))
	qt.Check(t, qt.IsTrue(pc.remoteRejectedRequest(0)))
	qt.Check(t, qt.IsTrue(pc.requestState.Requests.IsEmpty()))
}

func TestPeerWhoseMetadataIsWrongIsBanned(t *testing.T) {
	cl, tor, pc := hostilePeer(t, false)
	liar := &net.TCPAddr{IP: net.IPv4(192, 0, 2, 7), Port: 6881}
	pc.RemoteAddr = liar
	tor.conns[pc] = struct{}{}
	cl.lock()
	defer cl.unlock()
	qt.Assert(t, qt.IsNil(tor.setMetadataSize(1<<14+10)))
	pc.announcedMetadataSize = 1<<14 + 10
	pc.PeerExtensionIDs = map[pp.ExtensionName]pp.ExtensionNumber{}
	send := func(i, n int) error {
		pc.metadataRequests = []bool{true, true}
		return cl.gotMetadataExtensionMsg(fmt.Appendf(nil, "d8:msg_typei1e5:piecei%dee%s", i, bytes.Repeat([]byte{7}, n)), tor, pc)
	}
	qt.Check(t, qt.IsNil(send(0, 1<<14)))
	qt.Check(t, qt.IsNil(send(1, 10)))
	qt.Check(t, qt.IsTrue(tor.metadataApart))
	qt.Check(t, qt.IsFalse(cl.badPeerAddr(liar)))
	qt.Check(t, qt.IsNil(send(0, 1<<14)))
	delete(tor.conns, pc)
	qt.Check(t, qt.IsNotNil(send(1, 10)))
	qt.Check(t, qt.IsTrue(cl.badPeerAddr(liar)))
}

func TestChunkMustBeTheOneAskedFor(t *testing.T) {
	_, tor, _ := hostilePeer(t, true)
	tor.cl.lock()
	defer tor.cl.unlock()
	last := tor.pieceLength(0)
	good := Request{Index: 0, ChunkSpec: ChunkSpec{Begin: 0, Length: 2}}
	qt.Check(t, qt.IsNil(tor.checkValidReceiveChunk(good)))
	for _, r := range []Request{
		{Index: 0, ChunkSpec: ChunkSpec{Begin: 1, Length: 2}},
		{Index: 0, ChunkSpec: ChunkSpec{Begin: 0, Length: 16384}},
		{Index: 0, ChunkSpec: ChunkSpec{Begin: last - 1, Length: 2}},
	} {
		qt.Check(t, qt.IsNotNil(tor.checkValidReceiveChunk(r)), qt.Commentf("%+v", r))
	}
}

func TestHaveAllThenHaveNoneLeavesAvailabilityBalanced(t *testing.T) {
	cl, tor, pc := hostilePeer(t, true)
	cl.lock()
	defer cl.unlock()
	pc.onPeerHasAllPiecesNoTriggers()
	qt.Check(t, qt.HasLen(tor.connsWithAllPieces, 1))
	qt.Check(t, qt.IsNil(pc.peerSentHaveNone()))
	qt.Check(t, qt.HasLen(tor.connsWithAllPieces, 0))
	qt.Check(t, qt.Equals(tor.piece(0).availability(), 0))
}
