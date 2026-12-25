package bt

import (
	"context"
	"io"
	"os"
	"sync"
	"sync/atomic"
	"testing"
	"testing/iotest"
	"time"

	"github.com/anacrolix/log"
	qt "github.com/go-quicktest/qt"
	"github.com/stretchr/testify/assert"
	"github.com/stretchr/testify/require"
	"golang.org/x/time/rate"

	"yoru/internal/bt/internal/testutil"
)

func TestHolepunchConnect(t *testing.T) {
	greetingTempDir, mi := testutil.GreetingTestTorrent()
	defer os.RemoveAll(greetingTempDir)

	cfg := TestingConfig(t)
	cfg.Seed = true
	cfg.MaxAllocPeerRequestDataPerConn = 4
	cfg.DataDir = greetingTempDir
	cfg.DisablePEX = true
	cfg.Debug = true
	cfg.AcceptPeerConnections = false
	cfg.DisableTCP = true
	cfg.DialRateLimiter = rate.NewLimiter(0, 1)
	cfg.Logger = cfg.Logger.WithContextText("seeder")
	var punched atomic.Bool
	cfg.Callbacks.PeerConnAdded = append(cfg.Callbacks.PeerConnAdded, func(pc *PeerConn) {
		if pc.Discovery == PeerSourceUtHolepunch {
			punched.Store(true)
		}
	})
	seeder, err := NewClient(cfg)
	require.NoError(t, err)
	defer seeder.Close()
	defer testutil.ExportStatusWriter(seeder, "s", t)()
	seederTorrent, ok, err := seeder.AddTorrentSpec(TorrentSpecFromMetaInfo(mi))
	require.NoError(t, err)
	assert.True(t, ok)
	seederTorrent.VerifyData()

	cfg = TestingConfig(t)
	cfg.Seed = true
	cfg.DataDir = t.TempDir()
	cfg.AlwaysWantConns = true
	cfg.Logger = cfg.Logger.WithContextText("leecher")
	cfg.Debug = true
	leecher, err := NewClient(cfg)
	require.NoError(t, err)
	defer leecher.Close()
	defer testutil.ExportStatusWriter(leecher, "l", t)()

	cfg = TestingConfig(t)
	cfg.Seed = false
	cfg.DataDir = t.TempDir()
	cfg.MaxAllocPeerRequestDataPerConn = 4
	cfg.Debug = true
	cfg.NominalDialTimeout = time.Second
	cfg.Logger = cfg.Logger.WithContextText("leecher-leecher")
	leecherLeecher, _ := NewClient(cfg)
	require.NoError(t, err)
	defer leecherLeecher.Close()
	defer testutil.ExportStatusWriter(leecherLeecher, "ll", t)()
	leecherGreeting, ok, err := leecher.AddTorrentSpec(func() (ret *TorrentSpec) {
		ret = TorrentSpecFromMetaInfo(mi)
		ret.ChunkSize = 2
		return
	}())
	_ = leecherGreeting
	require.NoError(t, err)
	assert.True(t, ok)
	llg, ok, err := leecherLeecher.AddTorrentSpec(func() (ret *TorrentSpec) {
		ret = TorrentSpecFromMetaInfo(mi)
		ret.ChunkSize = 3
		return
	}())
	require.NoError(t, err)
	assert.True(t, ok)

	var wg sync.WaitGroup
	wg.Go(func() {
		r := llg.NewReader()
		defer r.Close()
		qt.Check(t, qt.IsNil(iotest.TestReader(r, []byte(testutil.GreetingFileContents))))
	})
	go seederTorrent.AddClientPeer(leecher)
	waitForConns(t, seederTorrent)
	go llg.AddClientPeer(leecher)
	waitForConns(t, llg)
	time.Sleep(time.Second)
	llg.cl.lock()
	targetAddr := seeder.ListenAddrs()[0]
	log.Printf("trying to initiate to %v", targetAddr)
	initiateConn(outgoingConnOpts{
		peerInfo: PeerInfo{
			Addr: targetAddr,
		},
		t:                       llg,
		skipHolepunchRendezvous: false,
		HeaderObfuscationPolicy: llg.cl.config.HeaderObfuscationPolicy,
	}, true)
	llg.cl.unlock()
	wg.Wait()

	qt.Check(t, qt.IsTrue(punched.Load()), qt.Commentf("the seeder connected because of the holepunch message"))
}

func waitForConns(t *testing.T, tt *Torrent) {
	t.Helper()
	waitForCount(t, "torrents with a connection", 1, func() int64 {
		return int64(min(totalConns([]*Torrent{tt}), 1))
	})
}

func TestUtpDirectDialMsg(t *testing.T) {
	t.Parallel()
	const network, msg = "udp4", "hello"
	ctx, cancel := context.WithTimeout(t.Context(), 30*time.Second)
	defer cancel()
	newUtpSocket := func() utpSocket {
		socket, err := NewUtpSocket(network, "localhost:0", log.Default)
		qt.Assert(t, qt.IsNil(err))
		return socket
	}
	first := newUtpSocket()
	defer first.Close()
	second := newUtpSocket()
	defer second.Close()
	got := make(chan string, 1)
	go func() {
		reader, err := second.Accept()
		if err != nil {
			got <- err.Error()
			return
		}
		defer reader.Close()
		b, err := io.ReadAll(reader)
		if err != nil {
			got <- err.Error()
			return
		}
		got <- string(b)
	}()
	writer, err := first.DialContext(ctx, network, second.Addr().String())
	qt.Assert(t, qt.IsNil(err))
	_, err = writer.Write([]byte(msg))
	qt.Check(t, qt.IsNil(err))
	qt.Check(t, qt.IsNil(writer.Close()))
	select {
	case b := <-got:
		qt.Check(t, qt.Equals(b, msg))
	case <-ctx.Done():
		t.Fatal("the message never arrived")
	}
}
