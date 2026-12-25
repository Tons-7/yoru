package bt

import (
	"bytes"
	"context"
	"errors"
	"io"
	"net"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"slices"
	"testing"
	"time"
	"weak"

	g "github.com/anacrolix/generics"
	"github.com/anacrolix/upnp"
	"github.com/go-quicktest/qt"

	"yoru/internal/bt/bencode"
	requestStrategy "yoru/internal/bt/internal/request-strategy"
	"yoru/internal/bt/internal/testutil"
	"yoru/internal/bt/metainfo"
	pp "yoru/internal/bt/peer_protocol"
	"yoru/internal/bt/smartban"
	"yoru/internal/bt/storage"
	"yoru/internal/bt/tracker"
)

func sortedRequests(d *desiredPeerRequests, rs ...RequestIndex) []RequestIndex {
	slices.SortFunc(rs, func(a, b RequestIndex) int {
		switch {
		case d.lessByValue(a, b):
			return -1
		case d.lessByValue(b, a):
			return 1
		}
		return 0
	})
	return rs
}

func TestOrderOfRequestsThatAreNotUrgent(t *testing.T) {
	cl := newTestingClient(t)
	tor := cl.newTorrentForTesting()
	tor._chunksPerRegularPiece = 2
	tor.pieceRequestOrder = []int{1, 0}
	tor.requestState = map[RequestIndex]requestState{}
	pc := cl.newConnection(nil, newConnectionOpts{network: "test"})
	pc.setTorrent(tor)
	at := func(p PiecePriority) *desiredPeerRequests {
		states := make([]g.Option[requestStrategy.PieceRequestOrderState], 2)
		for i := range states {
			states[i].Set(requestStrategy.PieceRequestOrderState{Priority: p})
		}
		return &desiredPeerRequests{peer: pc, pieceStates: states}
	}

	qt.Check(t, qt.DeepEquals(sortedRequests(at(PiecePriorityReadahead), 3, 1, 2, 0), []RequestIndex{0, 1, 2, 3}))
	qt.Check(t, qt.DeepEquals(sortedRequests(at(PiecePriorityNormal), 3, 1, 2, 0), []RequestIndex{2, 3, 0, 1}))

	tor.requestState[1] = requestState{peer: weak.Make(pc), when: time.Now()}
	qt.Check(t, qt.DeepEquals(sortedRequests(at(PiecePriorityNormal), 3, 1, 2, 0), []RequestIndex{1, 2, 3, 0}),
		qt.Commentf("a chunk already asked of this peer comes first"))
	delete(tor.requestState, 1)

	pc.peerChoking = true
	pc.peerAllowedFast.Add(0)
	qt.Check(t, qt.DeepEquals(sortedRequests(at(PiecePriorityNormal), 3, 1, 2, 0), []RequestIndex{0, 1, 2, 3}),
		qt.Commentf("while choked, the pieces the peer allows come first"))
}

func TestJumpedRequestsAreNotAskedAgainOfASlowPeer(t *testing.T) {
	cl := newTestingClient(t)
	tor := cl.newTorrentForTesting()
	const pieces, pieceLen = 64, 4 * defaultChunkSize
	qt.Assert(t, qt.IsNil(tor.setInfoUnlocked(&metainfo.Info{
		Pieces: make([]byte, metainfo.HashSize*pieces), Name: "x", PieceLength: pieceLen, Length: pieces * pieceLen,
	})))
	cl.lock()
	defer cl.unlock()
	for i := range pieces {
		tor.piece(i).storageCompletionOk = true
	}
	tor.updateAllPiecePriorities("test")
	for i := range pieces {
		tor.piece(i).priority = PiecePriorityNormal
		tor.updatePiecePriority(i, "test")
	}
	pc := cl.newConnection(nil, newConnectionOpts{network: "test"})
	pc.setTorrent(tor)
	pc.PeerExtensionBytes.SetBit(pp.ExtensionBitLtep, true)
	pc.initMessageWriter()
	qt.Assert(t, qt.IsNil(tor.addPeerConn(pc)))
	pc.onPeerHasAllPiecesNoTriggers()
	pc.peerChoking = false
	pc.queue.rate = float64(32*defaultChunkSize) / RequestQueueTime.Seconds()
	pc.updateRequests()
	before := map[RequestIndex]bool{}
	pc.requestState.Requests.Iterate(func(r RequestIndex) bool {
		before[r] = true
		return true
	})
	qt.Assert(t, qt.Equals(len(before), 32))
	far := -1
	for i := pieces - 1; i >= 0 && far < 0; i-- {
		if !before[RequestIndex(i)*4] && !before[RequestIndex(i)*4+3] {
			far = i
		}
	}
	tor.piece(far).priority = PiecePriorityNow
	tor.updatePiecePriority(far, "test")
	pc.updateRequests()
	pc.requestState.Requests.Iterate(func(r RequestIndex) bool {
		qt.Check(t, qt.IsFalse(before[r]), qt.Commentf("request %d was cancelled and asked again in one pass", r))
		return true
	})
	for r := range RequestIndex(4) {
		qt.Check(t, qt.IsTrue(pc.requestState.Requests.Contains(RequestIndex(far)*4+r)))
	}
}

func TestReadersInOnePieceAreOrderedTheSameEveryTime(t *testing.T) {
	cl, tt, r := readerOver(t, 1<<20)
	second := tt.Files()[0].NewReader()
	defer second.Close()
	gone, cancel := context.WithCancel(t.Context())
	cancel()
	r.Seek(32<<10, io.SeekStart)
	r.ReadContext(gone, make([]byte, 1))
	second.ReadContext(gone, make([]byte, 1))
	for range 20 {
		cl.lock()
		got := slices.Clone(tt.readerRequests())
		cl.unlock()
		qt.Assert(t, qt.DeepEquals(got, []RequestIndex{0, 2}))
	}
}

func readerOver(t *testing.T, size int) (*Client, *Torrent, Reader) {
	root := filepath.Join(t.TempDir(), "episode.mkv")
	qt.Assert(t, qt.IsNil(os.WriteFile(root, make([]byte, size), 0o644)))
	info := metainfo.Info{PieceLength: 64 << 10}
	qt.Assert(t, qt.IsNil(info.BuildFromFilePath(root)))
	b, err := bencode.Marshal(info)
	qt.Assert(t, qt.IsNil(err))
	mi := metainfo.MetaInfo{InfoBytes: b}
	cl := newTestingClient(t)
	cs := storage.NewFile(t.TempDir())
	t.Cleanup(func() { cs.Close() })
	tt, _ := cl.AddTorrentOpt(AddTorrentOpts{InfoHash: mi.HashInfoBytes(), InfoBytes: b, Storage: cs, DisableInitialPieceCheck: true})
	<-tt.GotInfo()
	r := tt.Files()[0].NewReader()
	t.Cleanup(func() { r.Close() })
	return cl, tt, r
}

func TestSeekMovesUrgencyToTheNewPlace(t *testing.T) {
	cl, tt, r := readerOver(t, 1<<20)
	gone, cancel := context.WithCancel(t.Context())
	cancel()
	urgent := func() (now []int) {
		cl.lock()
		defer cl.unlock()
		for i := range tt.numPieces() {
			if tt.piece(i).purePriority() == PiecePriorityNow {
				now = append(now, i)
			}
		}
		return
	}
	r.ReadContext(gone, make([]byte, 1))
	qt.Assert(t, qt.DeepEquals(urgent(), []int{0}))
	r.Seek(12*64<<10, io.SeekStart)
	r.ReadContext(gone, make([]byte, 1))
	qt.Assert(t, qt.DeepEquals(urgent(), []int{12}))
}

func TestCancelledReadSaysWhy(t *testing.T) {
	_, _, r := readerOver(t, 1<<20)
	ctx, cancel := context.WithCancelCause(t.Context())
	why := errors.New("the episode was closed")
	cancel(why)
	_, err := r.ReadContext(ctx, make([]byte, 1))
	qt.Assert(t, qt.ErrorIs(err, why))
}

func TestNextAnnounce(t *testing.T) {
	cl := newTestingClient(t)
	mi := testutil.GreetingMetaInfo()
	tt, _ := cl.AddTorrentOpt(AddTorrentOpts{InfoHash: mi.HashInfoBytes(), InfoBytes: mi.InfoBytes, DisableInitialPieceCheck: true,
		Storage: storage.NewFileWithCompletion(t.TempDir(), storage.NewMapPieceCompletion())})
	cl.lock()
	defer cl.unlock()
	cl.config.Seed = true
	d := &cl.regularTrackerAnnounceDispatcher
	key := torrentTrackerAnnouncerKey{ShortInfohash: *tt.canonicalShortInfohash(), url: "http://tracker/announce"}
	gone := torrentTrackerAnnouncerKey{ShortInfohash: shortInfohash{1}, url: key.url}
	saved := d.announceStates
	defer func() { d.announceStates = saved }()
	ask := func(k torrentTrackerAnnouncerKey, s announceState) (tracker.AnnounceEvent, time.Time) {
		d.announceStates = map[torrentTrackerAnnouncerKey]*announceState{k: &s}
		return d.nextAnnounceEvent(k)
	}
	now := time.Now()

	event, when := ask(key, announceState{})
	qt.Check(t, qt.Equals(event, tracker.Started))
	qt.Check(t, qt.IsFalse(when.After(now)))

	event, when = ask(key, announceState{Err: errors.New("refused"), lastAttemptCompleted: now})
	qt.Check(t, qt.Equals(event, tracker.Started))
	qt.Check(t, qt.IsTrue(when.Equal(now.Add(time.Minute))), qt.Commentf("a failed announce waits a minute, got %v", when.Sub(now)))

	ok := lastAnnounceOk{AnnouncedEvent: tracker.Started, Interval: 30 * time.Minute, Completed: now, NumPeers: 5}
	event, when = ask(key, announceState{lastOk: ok})
	qt.Check(t, qt.Equals(event, tracker.None))
	qt.Check(t, qt.IsTrue(when.Equal(now.Add(30*time.Minute))))

	tt.sawInitiallyIncompleteData = true
	for i := range tt.numPieces() {
		tt._completedPieces.Add(uint32(i))
	}
	event, _ = ask(key, announceState{lastOk: ok})
	qt.Check(t, qt.Equals(event, tracker.Completed))
	event, _ = ask(key, announceState{lastOk: ok, sentCompleted: true})
	qt.Check(t, qt.Equals(event, tracker.None))

	event, _ = ask(gone, announceState{lastOk: ok})
	qt.Check(t, qt.Equals(event, tracker.Stopped))
	stopped := ok
	stopped.AnnouncedEvent = tracker.Stopped
	for _, s := range []announceState{{}, {lastOk: stopped}, {lastOk: ok, Err: errors.New("refused")}} {
		event, when = ask(gone, s)
		qt.Check(t, qt.Equals(event, tracker.None))
		qt.Check(t, qt.IsTrue(when.IsZero()))
	}
}

type unreadableCompletion struct{ storage.PieceImpl }

func (unreadableCompletion) Completion() storage.Completion {
	return storage.Completion{Complete: true, Ok: true, Err: errors.New("record unreadable")}
}

type unreadableStorage struct{}

func (unreadableStorage) OpenTorrent(context.Context, *metainfo.Info, metainfo.Hash) (storage.TorrentImpl, error) {
	return storage.TorrentImpl{Piece: func(metainfo.Piece) storage.PieceImpl { return unreadableCompletion{} }}, nil
}

func TestUnreadableCompletionDoesNotStopTheTorrent(t *testing.T) {
	cl := newTestingClient(t)
	mi := testutil.GreetingMetaInfo()
	tt, _ := cl.AddTorrentOpt(AddTorrentOpts{InfoHash: mi.HashInfoBytes(), InfoBytes: mi.InfoBytes,
		Storage: unreadableStorage{}, DisableInitialPieceCheck: true})
	<-tt.GotInfo()
	cl.lock()
	defer cl.unlock()
	tt.setCachedPieceCompletionFromStorage(0)
	qt.Check(t, qt.IsFalse(tt.dataDownloadDisallowed.IsSet()))
	qt.Check(t, qt.IsFalse(tt.piece(0).storageCompletionOk))
	qt.Check(t, qt.IsFalse(tt.pieceComplete(0)))
	for range completionErrorLimit - 1 {
		tt.setCachedPieceCompletionFromStorage(0)
	}
	qt.Check(t, qt.IsTrue(tt.dataDownloadDisallowed.IsSet()), qt.Commentf("a store that keeps failing stops the torrent"))
}

type fakeRouter struct {
	external int
	err      error
	deleted  chan int
}

func (fakeRouter) ID() string                            { return "router" }
func (fakeRouter) GetLocalIPAddress() net.IP             { return net.IPv4(192, 168, 1, 2) }
func (fakeRouter) GetExternalIPAddress() (net.IP, error) { return net.IPv4(203, 0, 113, 9), nil }
func (r fakeRouter) AddPortMapping(upnp.Protocol, int, int, string, time.Duration) (int, error) {
	return r.external, r.err
}
func (r fakeRouter) DeletePortMapping(_ upnp.Protocol, port int) error {
	r.deleted <- port
	return nil
}

func TestPortMapping(t *testing.T) {
	cl, err := NewClient(TestingConfig(t))
	qt.Assert(t, qt.IsNil(err))
	local := cl.LocalPort()
	router := fakeRouter{external: local + 1, deleted: make(chan int, 8)}

	cl.addPortMapping(fakeRouter{err: errors.New("no")}, upnp.TCP, local, "id")
	qt.Check(t, qt.HasLen(cl.upnpMappings, 0))
	cl.addPortMapping(router, upnp.UDP, local, "id")
	cl.addPortMapping(router, upnp.TCP, local, "id")
	cl.addPortMapping(router, upnp.TCP, local, "id")
	qt.Check(t, qt.HasLen(cl.upnpMappings, 2))

	cl.Close()
	qt.Check(t, qt.HasLen(router.deleted, 2), qt.Commentf("every mapping is removed on close"))
	cl.addPortMapping(router, upnp.TCP, local, "id")
	qt.Check(t, qt.HasLen(router.deleted, 3), qt.Commentf("a mapping that lands after close is removed"))
}

func TestSmartBanForgets(t *testing.T) {
	c := smartban.Cache[string, int, string]{Hash: func(b []byte) string { return string(b) }}
	c.Init()
	qt.Check(t, qt.IsFalse(c.HasPeerForBlocks(slices.Values([]int{1}))))
	c.RecordBlock("liar", 1, []byte("bad"))
	c.RecordBlock("honest", 1, []byte("good"))
	c.RecordBlock("honest", 2, []byte("good"))
	qt.Check(t, qt.DeepEquals(c.CheckBlock(1, []byte("good")), []string{"liar"}))
	qt.Check(t, qt.IsTrue(c.HasPeerForBlocks(slices.Values([]int{9, 2}))))
	qt.Check(t, qt.IsFalse(c.HasPeerForBlocks(slices.Values([]int{9}))))
	c.ForgetBlockSeq(slices.Values([]int{1}))
	qt.Check(t, qt.HasLen(c.CheckBlock(1, []byte("good")), 0))
	qt.Check(t, qt.IsTrue(c.HasBlocks()))
	c.ForgetBlockSeq(slices.Values([]int{2}))
	qt.Check(t, qt.IsFalse(c.HasBlocks()))
}

func TestWebseedDownloadsWithoutPeers(t *testing.T) {
	dir := t.TempDir()
	path := filepath.Join(dir, "episode.mkv")
	qt.Assert(t, qt.IsNil(os.WriteFile(path, bytes.Repeat([]byte("yoru"), 50<<10), 0o644)))
	info := metainfo.Info{PieceLength: 64 << 10}
	qt.Assert(t, qt.IsNil(info.BuildFromFilePath(path)))
	b, err := bencode.Marshal(info)
	qt.Assert(t, qt.IsNil(err))
	mi := metainfo.MetaInfo{InfoBytes: b}
	asked := make(chan string, 64)
	files := http.FileServer(http.Dir(dir))
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		select {
		case asked <- r.Header.Get("Range"):
		default:
		}
		files.ServeHTTP(w, r)
	}))
	defer srv.Close()
	cl, err := NewClient(TestingConfig(t))
	qt.Assert(t, qt.IsNil(err))
	defer cl.Close()
	tt, _, err := cl.AddTorrentSpec(&TorrentSpec{
		AddTorrentOpts: AddTorrentOpts{InfoHash: mi.HashInfoBytes(), InfoBytes: mi.InfoBytes,
			Storage: storage.NewFileWithCompletion(t.TempDir(), storage.NewMapPieceCompletion())},
		Webseeds: []string{srv.URL + "/"},
	})
	qt.Assert(t, qt.IsNil(err))
	qt.Assert(t, qt.IsNil(tt.VerifyDataContext(t.Context())))
	tt.DownloadAll()
	select {
	case <-tt.Complete().On():
	case <-time.After(30 * time.Second):
		t.Fatal("the webseed did not finish the torrent")
	}
	select {
	case <-asked:
	default:
		t.Fatal("the file server was never asked")
	}
}

func TestWithoutWebseedsNothingIsPlannedForThem(t *testing.T) {
	cfg := TestingConfig(t)
	cfg.DisableWebseeds = true
	cl, err := NewClient(cfg)
	qt.Assert(t, qt.IsNil(err))
	defer cl.Close()
	qt.Check(t, qt.IsNil(cl.webseedRequestTimer))
	mi := testutil.GreetingMetaInfo()
	tt, _, err := cl.AddTorrentSpec(&TorrentSpec{
		AddTorrentOpts: AddTorrentOpts{InfoHash: mi.HashInfoBytes(), InfoBytes: mi.InfoBytes},
		Webseeds:       []string{"http://localhost:1/"},
	})
	qt.Assert(t, qt.IsNil(err))
	qt.Check(t, qt.HasLen(tt.webSeeds, 0))
	tt.DownloadAll()
	tt.Drop()
}

func TestHandshakeForATorrentThatIsNotLoaded(t *testing.T) {
	cl, err := NewClient(TestingConfig(t))
	qt.Assert(t, qt.IsNil(err))
	defer cl.Close()
	cl.AddTorrentInfoHash(metainfo.Hash{1})
	qt.Check(t, qt.IsTrue(cl.serves(metainfo.Hash{1})))
	qt.Check(t, qt.IsFalse(cl.serves(metainfo.Hash{2})))
}

func TestWatchedTorrentDialsWithoutQueueingBehindDownloads(t *testing.T) {
	cl, watched, r := readerOver(t, 1<<20)
	other, _ := cl.AddTorrentInfoHash(metainfo.Hash{9})
	for range 200 {
		cl.dialLimiter(other).Reserve()
	}
	qt.Check(t, qt.Equals(cl.dialLimiter(watched).Reserve().Delay(), 0))
	qt.Check(t, qt.IsTrue(cl.dialLimiter(other).Reserve().Delay() > time.Second))
	r.Close()
	qt.Check(t, qt.Equals(cl.dialLimiter(watched), cl.config.DialRateLimiter))
}

func TestDialStopsWaitingWhenTheTorrentGoes(t *testing.T) {
	cl := newTestingClient(t)
	tt, _ := cl.AddTorrentInfoHash(metainfo.Hash{1})
	time.AfterFunc(20*time.Millisecond, tt.Drop)
	started := time.Now()
	qt.Check(t, qt.IsNotNil(cl.waitToDial(tt, time.Minute)))
	qt.Check(t, qt.IsTrue(time.Since(started) < 10*time.Second))

	other, _ := cl.AddTorrentInfoHash(metainfo.Hash{2})
	qt.Check(t, qt.IsNil(cl.waitToDial(other, time.Millisecond)))
}
