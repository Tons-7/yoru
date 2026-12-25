package bt

import (
	"context"
	"errors"
	"io"
	"net"
	"net/http"
	"net/http/httptest"
	"net/url"
	"sync/atomic"
	"testing"
	"time"

	"github.com/go-quicktest/qt"

	"yoru/internal/bt/dht"
	"yoru/internal/bt/dht/krpc"
	"yoru/internal/bt/internal/testutil"
	"yoru/internal/bt/metainfo"
	"yoru/internal/bt/tracker"
)

func soon[T any](t *testing.T, v *T, now T) {
	old := *v
	*v = now
	t.Cleanup(func() { *v = old })
}

func TestAGoodPeerThatDropsOutIsTriedAgain(t *testing.T) {
	soon(t, &redialAfter, 20*time.Millisecond)
	for _, c := range []struct {
		name            string
		data            int64
		closedByUs      bool
		again, incoming bool
	}{
		{name: "gave data", data: 100, again: true},
		{name: "gave nothing"},
		{name: "closed by Yoru", data: 100, closedByUs: true},
		{name: "came in from an unknown port", data: 100, incoming: true},
	} {
		t.Run(c.name, func(t *testing.T) {
			cl, tor, pc := hostilePeer(t, false)
			cl.lock()
			cl.dialers = nil
			pc.RemoteAddr = &net.TCPAddr{IP: net.IPv4(192, 0, 2, 7), Port: 6881}
			pc.outgoing = !c.incoming
			pc._stats.BytesReadUsefulData.Add(c.data)
			tor.conns[pc] = struct{}{}
			if c.closedByUs {
				pc.close()
			}
			tor.dropConnection(pc)
			cl.unlock()
			time.Sleep(200 * time.Millisecond)
			cl.lock()
			defer cl.unlock()
			qt.Check(t, qt.Equals(tor.peers.Len() == 1, c.again))
		})
	}
}

func TestAPeerThatRefusesIsTriedAgainInASmallSwarm(t *testing.T) {
	soon(t, &redialAfter, 20*time.Millisecond)
	l, err := net.Listen("tcp", "127.0.0.1:0")
	qt.Assert(t, qt.IsNil(err))
	defer l.Close()
	var refused atomic.Int64
	go func() {
		for {
			c, err := l.Accept()
			if err != nil {
				return
			}
			refused.Add(1)
			c.Close()
		}
	}()
	cfg := TestingConfig(t)
	cfg.DisableUTP = true
	cl, err := NewClient(cfg)
	qt.Assert(t, qt.IsNil(err))
	defer cl.Close()
	tor, _ := cl.AddTorrentInfoHash(metainfo.Hash{1})
	tor.AddPeers([]PeerInfo{{Addr: l.Addr()}})
	deadline := time.Now().Add(10 * time.Second)
	for refused.Load() < 5 {
		if time.Now().After(deadline) {
			t.Fatalf("the peer was asked %d times", refused.Load())
		}
		time.Sleep(10 * time.Millisecond)
	}
}

type nobodyDht struct {
	DhtServer
	asked atomic.Int64
	fails bool
}

type nobodyFound struct{}

func (nobodyFound) Close() {}

func (nobodyFound) Peers() <-chan dht.PeersValues {
	c := make(chan dht.PeersValues)
	close(c)
	return c
}

func (s *nobodyDht) Announce([20]byte, int, bool) (DhtAnnounce, error) {
	s.asked.Add(1)
	if s.fails {
		return nil, errors.New("no network")
	}
	return nobodyFound{}, nil
}

func (s *nobodyDht) AddNode(krpc.NodeInfo) error { return nil }

func TestAMagnetNobodyAnsweredForAsksTheDhtAgainSoon(t *testing.T) {
	soon(t, &dhtRetryAfter, 10*time.Millisecond)
	for _, fails := range []bool{false, true} {
		cl := newTestingClient(t)
		tor, _ := cl.AddTorrentInfoHash(metainfo.Hash{1})
		s := &nobodyDht{fails: fails}
		ended := make(chan struct{})
		go func() {
			defer close(ended)
			tor.dhtAnnouncer(s)
		}()
		deadline := time.Now().Add(10 * time.Second)
		for s.asked.Load() < 4 {
			if time.Now().After(deadline) {
				t.Fatalf("fails %v: the DHT was asked %d times", fails, s.asked.Load())
			}
			time.Sleep(time.Millisecond)
		}
		tor.Drop()
		cl.event.Broadcast()
		<-ended
	}
}

type silentDialer struct{}

func (silentDialer) Dial(ctx context.Context, _ string) (net.Conn, error) {
	<-ctx.Done()
	return nil, ctx.Err()
}

func (silentDialer) DialerNetwork() string { return "tcp" }

func onePieceInfo() *metainfo.Info {
	return &metainfo.Info{Pieces: make([]byte, metainfo.HashSize), Name: "x", PieceLength: 1 << 14, Length: 1 << 14}
}

func TestLookupsAndReadersDialFirst(t *testing.T) {
	cl := newTestingClient(t)
	cl.lock()
	cl.dialers = []Dialer{silentDialer{}}
	cl.config.TotalHalfOpenConns = 1
	cl.unlock()
	busy, _ := cl.AddTorrentInfoHash(metainfo.Hash{3})
	busy.initialPieceCheckDisabled = true
	qt.Assert(t, qt.IsNil(busy.setInfoUnlocked(onePieceInfo())))
	cl.lock()
	busy.halfOpen = map[string]map[outgoingConnAttemptKey]*PeerInfo{"dead": {}}
	cl.unlock()
	defer func() {
		cl.lock()
		busy.halfOpen = nil
		cl.unlock()
	}()
	download, _ := cl.AddTorrentInfoHash(metainfo.Hash{1})
	magnet, _ := cl.AddTorrentInfoHash(metainfo.Hash{2})
	download.initialPieceCheckDisabled = true
	qt.Assert(t, qt.IsNil(download.setInfoUnlocked(onePieceInfo())))
	download.DownloadAll()
	cl.lock()
	download.piece(0).storageCompletionOk = true
	download.updatePiecePriority(0, "test")
	qt.Check(t, qt.IsTrue(download.wantOutgoingConns()))
	cl.unlock()
	peer := []PeerInfo{{Addr: &net.TCPAddr{IP: net.IPv4(192, 0, 2, 7), Port: 6881}}}
	halfOpen := func(tor *Torrent) int {
		cl.lock()
		defer cl.unlock()
		return len(tor.halfOpen)
	}
	qt.Check(t, qt.Equals(cl.dialLimiter(download), cl.config.DialRateLimiter))
	qt.Check(t, qt.Equals(cl.dialLimiter(magnet), cl.lookupDials))
	download.AddPeers(peer)
	magnet.AddPeers(peer)
	qt.Check(t, qt.Equals(halfOpen(download), 0))
	qt.Check(t, qt.Equals(halfOpen(magnet), 1))
	r := download.NewReader()
	defer r.Close()
	cl.lock()
	download.openNewConns()
	cl.unlock()
	qt.Check(t, qt.Equals(halfOpen(download), 1))
}

func TestWhenATorrentAsksItsTrackersAgain(t *testing.T) {
	cl := newTestingClient(t)
	cl.lock()
	cl.config.Seed = true
	cl.config.StopSeedingWhenComplete = true
	cl.unlock()
	tor, _ := cl.AddTorrentInfoHash(metainfo.Hash{1})
	tor.initialPieceCheckDisabled = true
	d := &cl.regularTrackerAnnounceDispatcher
	key := torrentTrackerAnnouncerKey{ShortInfohash: metainfo.Hash{1}, url: "http://tracker.test"}
	now := time.Now()
	next := func(s announceState) (tracker.AnnounceEvent, time.Duration) {
		d.announceStates = map[torrentTrackerAnnouncerKey]*announceState{key: &s}
		event, when := d.nextAnnounceEvent(key)
		if when.IsZero() || when == announceDueNow {
			return event, time.Duration(when.Unix())
		}
		return event, when.Sub(now)
	}
	answered := func(peers int) announceState {
		return announceState{lastOk: lastAnnounceOk{Completed: now, Interval: 30 * time.Minute, NumPeers: peers}}
	}
	failed := func(times int) announceState {
		return announceState{Err: errors.New("dead"), failures: times, lastAttemptCompleted: now}
	}
	check := func(what string, s announceState, event tracker.AnnounceEvent, want time.Duration) {
		t.Helper()
		gotEvent, got := next(s)
		if gotEvent != event || got != want {
			t.Errorf("%s: %v in %v, want %v in %v", what, gotEvent, got, event, want)
		}
	}
	dueNow, never := time.Duration(announceDueNow.Unix()), time.Duration(time.Time{}.Unix())
	busy := cl.newConnection(nil, newConnectionOpts{network: "test"})
	cl.lock()
	defer cl.unlock()

	check("wanted", announceState{}, tracker.Started, dueNow)
	check("wanted, the peers it got are gone", answered(2), tracker.None, starvingReannounceAfter)
	tor.conns[busy] = struct{}{}
	check("wanted and connected", answered(2), tracker.None, 30*time.Minute)
	delete(tor.conns, busy)
	check("wanted, tracker dead for long", failed(9), tracker.Started, time.Minute)

	qt.Assert(t, qt.IsNil(tor.setInfo(onePieceInfo())))
	tor.onSetInfo()
	tor.piece(0).storageCompletionOk = true
	tor.piece(0).priority.Raise(PiecePriorityNormal)
	tor.updatePiecePriority(0, "test")
	qt.Assert(t, qt.IsTrue(tor.needData()))
	check("chosen", announceState{}, tracker.Started, dueNow)
	tor.disallowDataDownloadLocked()
	tor.dataUploadDisallowed = true
	check("paused", announceState{}, tracker.None, never)
	tor.dataUploadDisallowed = false
	tor.dataDownloadDisallowed.Clear()
	tor.piece(0).priority = PiecePriorityNone
	tor.updatePiecePriority(0, "test")
	qt.Assert(t, qt.IsFalse(tor.needData()))
	check("nothing to fetch", announceState{}, tracker.None, never)
	check("nothing to fetch any more", answered(2), tracker.None, never)
	cl.config.StopSeedingWhenComplete = false
	check("sharing", announceState{}, tracker.Started, dueNow)
	check("sharing", answered(2), tracker.None, 30*time.Minute)
	check("sharing, one failure", failed(1), tracker.Started, time.Minute)
	check("sharing, third failure", failed(3), tracker.Started, 4*time.Minute)
	check("sharing, tracker dead for long", failed(40), tracker.Started, 30*time.Minute)
	d.announceStates = nil
}

func TestATorrentWithDataToFetchIsAnnouncedFirst(t *testing.T) {
	due := nextAnnounceStateInput{When: announceDueNow, AnnounceEvent: tracker.Started}
	wanted := nextAnnounceInput{nextAnnounceStateInput: due, overdue: true, infohashActive: 1}
	wanted.torrent.Set(nextAnnounceTorrentInput{NeedData: true, WantPeers: true})
	finished := nextAnnounceInput{nextAnnounceStateInput: due, overdue: true}
	finished.torrent.Set(nextAnnounceTorrentInput{WantPeers: true})
	if compareNextAnnounce(wanted, finished) >= 0 {
		t.Error("a release that is being announced elsewhere waits behind finished downloads")
	}
}

func TestATorrentAddedAgainTellsAllItsTrackers(t *testing.T) {
	release := make(chan struct{})
	started := make(chan string, 16)
	leaving := make(chan string, 16)
	var tiers [][]string
	for _, name := range []string{"a", "b", "c"} {
		srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			switch r.URL.Query().Get("event") {
			case "started":
				started <- name
			case "stopped":
				leaving <- name
				<-release
			}
			io.WriteString(w, "d8:intervali1800e5:peers0:e")
		}))
		defer srv.Close()
		tiers = append(tiers, []string{srv.URL + "/announce"})
	}
	all := func(what string, c chan string) {
		t.Helper()
		seen := map[string]bool{}
		deadline := time.After(10 * time.Second)
		for len(seen) < 3 {
			select {
			case name := <-c:
				seen[name] = true
			case <-deadline:
				t.Fatalf("%s: only %v", what, seen)
			}
		}
	}
	cfg := TestingConfig(t)
	cfg.DisableTrackers = false
	cl, err := NewClient(cfg)
	qt.Assert(t, qt.IsNil(err))
	defer cl.Close()
	mi := testutil.GreetingMetaInfo()
	mi.AnnounceList = tiers
	tor, err := cl.AddTorrent(mi)
	qt.Assert(t, qt.IsNil(err))
	tor.DownloadAll()
	all("first start", started)
	time.Sleep(100 * time.Millisecond)
	tor.Drop()
	all("goodbye", leaving)
	tor, err = cl.AddTorrent(mi)
	qt.Assert(t, qt.IsNil(err))
	tor.DownloadAll()
	close(release)
	all("second start", started)
}

func TestAFinishedTorrentLeavesTheTrackerTimerRunning(t *testing.T) {
	cl := newTestingClient(t)
	cl.lock()
	defer cl.unlock()
	d := &cl.regularTrackerAnnounceDispatcher
	qt.Assert(t, qt.IsNil(cl.startTrackerAnnouncer(&url.URL{Scheme: "http", Host: "tracker.test"}, "http://tracker.test")))
	done := torrentTrackerAnnouncerKey{ShortInfohash: metainfo.Hash{1}, url: "http://tracker.test"}
	waiting := torrentTrackerAnnouncerKey{ShortInfohash: metainfo.Hash{2}, url: "http://tracker.test"}
	soon := time.Now().Add(time.Minute)
	finished, later := nextAnnounceInput{}, nextAnnounceInput{}
	finished.overdue = true
	later.When = soon
	d.announceData.Create(done, finished)
	d.announceData.Create(waiting, later)
	defer func() {
		d.announceData.Delete(done)
		d.announceData.Delete(waiting)
	}()
	d.updateOverdue()
	got, ok := d.announceData.Get(done)
	qt.Assert(t, qt.IsTrue(ok))
	qt.Check(t, qt.IsFalse(got.overdue))
	qt.Check(t, qt.IsTrue(compareNextAnnounce(later, got) < 0))
}
