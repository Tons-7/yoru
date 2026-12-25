package bt

import (
	"bytes"
	"context"
	"errors"
	"io"
	"math/rand/v2"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"testing"
	"time"

	g "github.com/anacrolix/generics"
	"github.com/go-quicktest/qt"

	"yoru/internal/bt/hybridtest"
	"yoru/internal/bt/metainfo"
	pp "yoru/internal/bt/peer_protocol"
	"yoru/internal/bt/storage"
	infohash_v2 "yoru/internal/bt/types/infohash-v2"
)

const hybridPiece = 64 << 10

func noise(n int) []byte {
	src := rand.New(rand.NewPCG(uint64(n), 7))
	b := make([]byte, n)
	for i := range b {
		b[i] = byte(src.Uint32())
	}
	return b
}

func hybridPack() []hybridtest.File {
	return []hybridtest.File{
		{Name: "a.nfo", Data: noise(100)},
		{Name: "b.mkv", Data: noise(3*hybridPiece + 17)},
		{Name: "c.mkv", Data: noise(2*hybridPiece + 40_000)},
	}
}

func announceCounter(t *testing.T) (url string, asked chan string) {
	asked = make(chan string, 64)
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		select {
		case asked <- r.URL.Query().Get("info_hash"):
		default:
		}
		w.Write([]byte("d8:intervali1800e5:peers0:e"))
	}))
	t.Cleanup(srv.Close)
	return srv.URL + "/announce", asked
}

func waitForAnnounces(t *testing.T, asked chan string, want ...metainfo.Hash) {
	t.Helper()
	left := map[string]bool{}
	for _, h := range want {
		left[string(h[:])] = true
	}
	deadline := time.After(10 * time.Second)
	for len(left) > 0 {
		select {
		case got := <-asked:
			delete(left, got)
		case <-deadline:
			t.Fatalf("%d of %d hashes were never announced", len(left), len(want))
		}
	}
}

func trackedClient(t *testing.T) *Client {
	cfg := TestingConfig(t)
	cfg.DisableTrackers = false
	cl, err := NewClient(cfg)
	qt.Assert(t, qt.IsNil(err))
	t.Cleanup(func() { cl.Close() })
	return cl
}

func TestASavedHybridTorrentLoadsWithItsTrackers(t *testing.T) {
	url, asked := announceCounter(t)
	mi := hybridtest.MetaInfo(hybridtest.Info("pack", hybridPiece, hybridPack()))
	mi.Announce = url
	cl := trackedClient(t)
	tt, err := cl.AddTorrent(mi)
	qt.Assert(t, qt.IsNil(err))
	tt.DownloadAll()
	v1, v2 := mi.HashInfoBytes(), infohash_v2.HashBytes(mi.InfoBytes)
	for _, short := range []metainfo.Hash{v1, *v2.ToShort()} {
		got, _ := cl.Torrent(short)
		qt.Check(t, qt.Equals(got, tt))
	}
	waitForAnnounces(t, asked, v1, *v2.ToShort())
	tt.Drop()
	cl.lock()
	defer cl.unlock()
	qt.Check(t, qt.HasLen(cl.torrentsByShortHash, 0))
}

func TestASavedV2OnlyTorrentLoads(t *testing.T) {
	url, asked := announceCounter(t)
	info, layers := hybridtest.Info("pack", hybridPiece, hybridPack())
	info.Files, info.Pieces = nil, nil
	mi := hybridtest.MetaInfo(info, layers)
	mi.Announce = url
	cl := trackedClient(t)
	tt, err := cl.AddTorrent(mi)
	qt.Assert(t, qt.IsNil(err))
	tt.DownloadAll()
	v2 := infohash_v2.HashBytes(mi.InfoBytes)
	short := *v2.ToShort()
	qt.Check(t, qt.Equals(tt.InfoHash(), short))
	got, _ := cl.Torrent(short)
	qt.Check(t, qt.Equals(got, tt))
	waitForAnnounces(t, asked, short)
	cl.lock()
	defer cl.unlock()
	qt.Check(t, qt.HasLen(cl.torrentsByShortHash, 1))
}

func TestUnwantedV2PiecesAreNotPending(t *testing.T) {
	info, layers := hybridtest.Info("pack", hybridPiece, hybridPack())
	info.Files, info.Pieces = nil, nil
	mi := hybridtest.MetaInfo(info, layers)
	done := storage.NewMapPieceCompletion()
	v2 := infohash_v2.HashBytes(mi.InfoBytes)
	for i := range info.NumPieces() {
		done.Set(metainfo.PieceKey{InfoHash: *v2.ToShort(), Index: i}, false)
	}
	spec := TorrentSpecFromMetaInfo(mi)
	spec.Storage = storage.NewFileWithCompletion(t.TempDir(), done)
	cl := newTestingClient(t)
	tt, _, err := cl.AddTorrentSpec(spec)
	qt.Assert(t, qt.IsNil(err))
	needs := func() bool {
		cl.lock()
		defer cl.unlock()
		return tt.needData()
	}
	qt.Check(t, qt.IsFalse(needs()))
	tt.DownloadAll()
	qt.Check(t, qt.IsTrue(needs()))
}

func TestTorrentsWithoutAUsableHashAreRefused(t *testing.T) {
	cl := newTestingClient(t)
	v2 := infohash_v2.HashBytes([]byte("x"))
	same := &TorrentSpec{}
	same.InfoHash = *v2.ToShort()
	same.InfoHashV2 = g.Some(v2)
	for _, spec := range []*TorrentSpec{{}, same} {
		_, _, err := cl.AddTorrentSpec(spec)
		qt.Check(t, qt.IsNotNil(err))
	}
	_, err := cl.AddMagnet("magnet:?xt=urn:btih:0000000000000000000000000000000000000000")
	qt.Check(t, qt.IsNotNil(err))
	qt.Check(t, qt.HasLen(cl.Torrents(), 0))
}

func TestABadHybridTorrentIsRefused(t *testing.T) {
	cl := newTestingClient(t)
	for name, spoil := range map[string]func(*metainfo.Info){
		"no v1 files":     func(i *metainfo.Info) { i.Files = nil },
		"no v1 pieces":    func(i *metainfo.Info) { i.Pieces = nil },
		"v1 cut short":    func(i *metainfo.Info) { i.Files = i.Files[:len(i.Files)-1] },
		"v1 last smaller": func(i *metainfo.Info) { i.Files[len(i.Files)-1].Length-- },
		"v1 much longer":  func(i *metainfo.Info) { i.Files[0].Length += hybridPiece },
	} {
		info, layers := hybridtest.Info("pack", hybridPiece, hybridPack())
		spoil(&info)
		_, err := cl.AddTorrent(hybridtest.MetaInfo(info, layers))
		qt.Check(t, qt.IsNotNil(err), qt.Commentf(name))
	}
	qt.Check(t, qt.HasLen(cl.Torrents(), 0))
}

func TestTheEndOfAHybridPackCanBeRead(t *testing.T) {
	dir := t.TempDir()
	files := hybridPack()
	for _, f := range files {
		p := filepath.Join(dir, "pack", f.Name)
		qt.Assert(t, qt.IsNil(os.MkdirAll(filepath.Dir(p), 0o755)))
		qt.Assert(t, qt.IsNil(os.WriteFile(p, f.Data, 0o644)))
	}
	cl := newTestingClient(t)
	mi := hybridtest.MetaInfo(hybridtest.Info("pack", hybridPiece, files))
	spec := TorrentSpecFromMetaInfo(mi)
	spec.Storage = storage.NewFileWithCompletion(dir, storage.NewMapPieceCompletion())
	tt, _, err := cl.AddTorrentSpec(spec)
	qt.Assert(t, qt.IsNil(err))
	qt.Assert(t, qt.IsNil(tt.VerifyData()))
	qt.Check(t, qt.Equals(tt.BytesCompleted(), tt.Length()))
	qt.Check(t, qt.Equals(tt.numPieces(), tt.info.NumPieces()))
	for i, f := range tt.Files() {
		func() {
			r := f.NewReader()
			defer r.Close()
			ctx, cancel := context.WithTimeout(t.Context(), 5*time.Second)
			defer cancel()
			r.SetContext(ctx)
			got, err := io.ReadAll(io.LimitReader(r, f.Length()))
			qt.Check(t, qt.IsNil(err), qt.Commentf("%s", f.Path()))
			qt.Check(t, qt.IsTrue(bytes.Equal(got, files[i].Data)), qt.Commentf("%s", f.Path()))
		}()
	}
}

func TestHashesOfAFileEndingOnePiecePastABlockAreAskedFor(t *testing.T) {
	cl := newTestingClient(t)
	const piece = 16 << 10
	mi := hybridtest.MetaInfo(hybridtest.Info("pack", piece, []hybridtest.File{
		{Name: "a.nfo", Data: noise(100)},
		{Name: "b.mkv", Data: make([]byte, 512*piece+1)},
		{Name: "c.mkv", Data: noise(3 * piece)},
	}))
	mi.PieceLayers = nil
	tt, err := cl.AddTorrent(mi)
	qt.Assert(t, qt.IsNil(err))
	pc := cl.newConnection(nil, newConnectionOpts{network: "test"})
	pc.setTorrent(tt)
	pc.v2 = true
	pc.initMessageWriter()
	cl.lock()
	defer cl.unlock()
	for i := 1; i < 514; i++ {
		pc._peerPieces.Add(uint32(i))
	}
	pc.requestMissingHashes()
	b := (*tt.files)[1]
	asked := map[pp.Integer]pp.Integer{}
	for hr := range pc.sentHashRequests {
		qt.Check(t, qt.Equals(hr.piecesRoot, b.piecesRoot.Unwrap()))
		asked[hr.index] = hr.length
	}
	qt.Check(t, qt.DeepEquals(asked, map[pp.Integer]pp.Integer{0: 512, 512: 2}))
}

func TestAReadThatFailsAfterTheTorrentClosedIsLetGo(t *testing.T) {
	cl, tor, pc := hostilePeer(t, true)
	tor.Drop()
	cl.lock()
	defer cl.unlock()
	r := Request{ChunkSpec: ChunkSpec{Length: 2}}
	pc.unreadPeerRequests = map[Request]uint64{r: 1}
	pc.peerRequestDataReadFailed(errors.New("the drive is gone"), r)
	qt.Check(t, qt.HasLen(pc.unreadPeerRequests, 0))
}

func TestATrackerThatAnswersAfterCloseDoesNotPanic(t *testing.T) {
	waiting, answer := make(chan struct{}, 8), make(chan struct{})
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		waiting <- struct{}{}
		<-answer
		w.Write([]byte("d8:intervali1800e5:peers0:e"))
	}))
	defer srv.Close()
	mi := hybridtest.MetaInfo(hybridtest.Info("pack", hybridPiece, hybridPack()))
	mi.Announce = srv.URL + "/announce"
	cl := trackedClient(t)
	tt, err := cl.AddTorrent(mi)
	qt.Assert(t, qt.IsNil(err))
	tt.DownloadAll()
	<-waiting
	d := &cl.regularTrackerAnnounceDispatcher
	tt.Drop()
	cl.lock()
	d.close()
	cl.unlock()
	close(answer)
	deadline := time.Now().Add(10 * time.Second)
	for {
		cl.lock()
		left := d.trackerAnnouncing.Len()
		cl.unlock()
		if left == 0 {
			return
		}
		if time.Now().After(deadline) {
			t.Fatal("the late announce never finished")
		}
		time.Sleep(10 * time.Millisecond)
	}
}

func TestResettingAPieceForgetsItsChunks(t *testing.T) {
	cl, tor, pc := hostilePeer(t, true)
	p := tor.piece(0)
	cl.lock()
	p.unpendChunkIndex(0)
	pc.onDirtiedPiece(0)
	cl.unlock()
	p.Reset()
	cl.lock()
	defer cl.unlock()
	qt.Check(t, qt.IsFalse(p.hasDirtyChunks()))
	qt.Check(t, qt.HasLen(p.dirtiers, 0))
	qt.Check(t, qt.HasLen(pc.peerTouchedPieces, 0))
}

func TestAWatchedTorrentIsCheckedWhileOthersFillTheHashers(t *testing.T) {
	cl, tor, _ := hostilePeer(t, true)
	qt.Assert(t, qt.IsNil(tor.VerifyData()))
	cl.lock()
	defer cl.unlock()
	for deadline := time.Now().Add(5 * time.Second); tor.activePieceHashes > 0 && time.Now().Before(deadline); {
		cl.unlock()
		time.Sleep(time.Millisecond)
		cl.lock()
	}
	tor.piecesQueuedForHash.Add(0)
	cl.activePieceHashers += cl.maxActivePieceHashers()
	defer func() { cl.activePieceHashers -= cl.maxActivePieceHashers() }()
	qt.Check(t, qt.IsFalse(tor.considerStartingHashers()))
	tor.readers = map[*reader]struct{}{{}: {}}
	qt.Check(t, qt.IsTrue(tor.considerStartingHashers()))
	tor.activePieceHashes++
	qt.Check(t, qt.IsFalse(tor.considerStartingHashers()))
	tor.activePieceHashes--
	tor.readers = nil
	tor.piecesQueuedForHash.Remove(0)
}
