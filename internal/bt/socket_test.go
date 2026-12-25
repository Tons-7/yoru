package bt

import (
	"context"
	"fmt"
	"net"
	"os"
	"testing"
	"time"

	"github.com/anacrolix/log"
	"github.com/go-quicktest/qt"
)

func TestAMissingAddressFamilyIsSkipped(t *testing.T) {
	err := fmt.Errorf("listen: %w", &net.OpError{Op: "listen", Net: "tcp6", Err: os.NewSyscallError("socket", errFamilyUnsupported)})
	qt.Check(t, qt.IsTrue(isUnsupportedNetworkError(err)))
	other := &net.OpError{Op: "listen", Net: "tcp6", Err: os.NewSyscallError("socket", os.ErrPermission)}
	qt.Check(t, qt.IsFalse(isUnsupportedNetworkError(other)))
}

func TestOnlyAnAddressThatAnswersIsRemembered(t *testing.T) {
	cl, tor, _ := hostilePeer(t, false)
	from := &net.TCPAddr{IP: net.IPv4(10, 0, 0, 9).To4(), Port: 50123}
	for _, c := range []struct {
		network  string
		outgoing bool
		port     int
		want     string
	}{
		{"tcp4", true, 0, "10.0.0.9:50123"},
		{"tcp4", false, 0, ""},
		{"tcp4", false, 6881, "10.0.0.9:6881"},
		{"udp4", false, 0, "10.0.0.9:50123"},
	} {
		pc := cl.newConnection(nil, newConnectionOpts{network: c.network, outgoing: c.outgoing, remoteAddr: from})
		pc.setTorrent(tor)
		pc.PeerListenPort = c.port
		addr, ok := pc.DialAddr()
		qt.Check(t, qt.Equals(ok, c.want != ""))
		if ok {
			qt.Check(t, qt.Equals(addr.String(), c.want))
		}
	}
}

func TestClosingTheUtpSocketFreesItsPort(t *testing.T) {
	silent, err := net.ListenPacket("udp4", "127.0.0.1:0")
	qt.Assert(t, qt.IsNil(err))
	defer silent.Close()
	s, err := listenUtp("udp4", "127.0.0.1:0", log.Default)
	qt.Assert(t, qt.IsNil(err))
	addr := s.Addr().String()
	dialed := make(chan struct{})
	go func() {
		defer close(dialed)
		s.Dial(context.Background(), silent.LocalAddr().String())
	}()
	silent.SetReadDeadline(time.Now().Add(5 * time.Second))
	_, _, err = silent.ReadFrom(make([]byte, 100))
	qt.Assert(t, qt.IsNil(err))
	s.Close()
	again, err := net.ListenPacket("udp4", addr)
	qt.Assert(t, qt.IsNil(err))
	again.Close()
	<-dialed
}
