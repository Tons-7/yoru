package utp

import (
	"errors"
	"net"
	"testing"
	"time"
)

func quietConn(t *testing.T) (*Conn, net.PacketConn) {
	t.Helper()
	remote, err := net.ListenPacket("udp4", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { remote.Close() })
	s, err := NewSocket("udp4", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { s.CloseNow() })
	mu.Lock()
	defer mu.Unlock()
	c, ok := s.ackSyn(syn{seq_nr: 1, conn_id: 10, addr: remote.LocalAddr().String()})
	if !ok {
		t.Fatal("no connection")
	}
	c.peerWndSize = 1 << 20
	c.updateCanWrite()
	return c, remote
}

func TestPacketsStillOnTheirWayAreNotSkipped(t *testing.T) {
	c, _ := quietConn(t)
	mu.Lock()
	defer mu.Unlock()
	for range 20 {
		if _, err := c.write(stData, c.send_id, []byte("x"), c.seq_nr); err != nil {
			t.Fatal(err)
		}
	}
	sends := append([]*send(nil), c.unackedSends...)
	base := c.lastAck
	for arrived := 1; arrived <= 3; arrived++ {
		var mask selectiveAckBitmask
		for i := range arrived {
			mask.SetBit(i)
		}
		c.applyAcks(header{Type: stState, AckNr: base, Extensions: []extensionField{{Type: extensionTypeSelectiveAck, Bytes: mask.Bytes}}})
	}
	if sends[0].acksSkipped != 3 {
		t.Errorf("the lost packet was skipped %d times, want 3", sends[0].acksSkipped)
	}
	for i, s := range sends[4:] {
		if s.acksSkipped != 0 {
			t.Errorf("packet %d, still on its way, was skipped %d times", i+4, s.acksSkipped)
		}
	}
}

func TestALostPacketIsResentOnce(t *testing.T) {
	c, remote := quietConn(t)
	mu.Lock()
	c.latencies = []time.Duration{time.Minute}
	c.write(stData, c.send_id, []byte("x"), c.seq_nr)
	nr := c.lastAck + 1
	for range 3 {
		c.ackSkipped(nr)
	}
	mu.Unlock()
	remote.SetReadDeadline(time.Now().Add(500 * time.Millisecond))
	data := 0
	b := make([]byte, maxRecvSize)
	for {
		n, _, err := remote.ReadFrom(b)
		if err != nil {
			break
		}
		var h header
		if _, err := h.Unmarshal(b[:n]); err == nil && h.Type == stData {
			data++
		}
	}
	if data != 2 {
		t.Errorf("the packet went out %d times, want 2", data)
	}
}

func TestEmptyingAFullBufferTellsThePeer(t *testing.T) {
	c, remote := quietConn(t)
	mu.Lock()
	c.readBuf = make([]byte, readBufferLen)
	c.sendState()
	mu.Unlock()
	if n, err := c.Read(make([]byte, readBufferLen)); n != readBufferLen || err != nil {
		t.Fatalf("read %d, %v", n, err)
	}
	remote.SetReadDeadline(time.Now().Add(2 * time.Second))
	b := make([]byte, maxRecvSize)
	full := false
	for {
		n, _, err := remote.ReadFrom(b)
		if err != nil {
			t.Fatalf("no packet with the free room (saw it full: %v): %v", full, err)
		}
		var h header
		if _, err := h.Unmarshal(b[:n]); err != nil {
			t.Fatal(err)
		}
		if h.WndSize == 0 {
			full = true
		} else if full {
			return
		}
	}
}

func TestClosingEndsTheOtherReaders(t *testing.T) {
	s, err := NewSocket("udp4", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	ended := make(chan error, 1)
	go func() {
		_, _, err := s.ReadFrom(make([]byte, 100))
		ended <- err
	}()
	s.CloseNow()
	select {
	case err := <-ended:
		if !errors.Is(err, net.ErrClosed) {
			t.Errorf("reader ended with %v", err)
		}
	case <-time.After(5 * time.Second):
		t.Fatal("a reader still waits on a closed socket")
	}
}
