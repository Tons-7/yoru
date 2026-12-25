package utp

import (
	"bytes"
	"errors"
	"io"
	"net"
	"sync"
	"sync/atomic"
	"syscall"
	"testing"
	"time"
)

func TestResendsWaitAtLeastHalfASecond(t *testing.T) {
	c, _ := quietConn(t)
	mu.Lock()
	defer mu.Unlock()
	for _, l := range []time.Duration{0, time.Millisecond, 20 * time.Millisecond} {
		c.latencies = []time.Duration{l}
		for range 50 {
			if got := c.resendTimeout(); got < 500*time.Millisecond {
				t.Fatalf("with %v of delay a packet is sent again after %v", l, got)
			}
		}
	}
	c.latencies = []time.Duration{time.Second}
	if got := c.resendTimeout(); got < 2*time.Second || got > 4*time.Second {
		t.Errorf("with a second of delay a packet is sent again after %v", got)
	}
}

func TestAResentGreetingSaysNothingAboutTheDelay(t *testing.T) {
	c, _ := quietConn(t)
	mu.Lock()
	defer mu.Unlock()
	for _, k := range []struct {
		kind    st
		resends int
		counted bool
	}{{stSyn, 1, false}, {stSyn, 0, true}, {stData, 1, true}} {
		c.latencies = nil
		c.write(k.kind, c.send_id, []byte("x"), c.seq_nr)
		c.unackedSends[0].numResends = k.resends
		c.ack(c.lastAck + 1)
		if (len(c.latencies) == 1) != k.counted {
			t.Errorf("%v sent again %d times: %d delays noted", k.kind, k.resends, len(c.latencies))
		}
	}
}

func TestPacketsFarAheadOfALostOneAreKept(t *testing.T) {
	c, _ := quietConn(t)
	mu.Lock()
	defer mu.Unlock()
	next := c.ack_nr + 1
	data := make([]byte, 1000)
	deliver := func(nr uint16) {
		c.processDelivery(header{Type: stData, Version: 1, ConnID: c.recv_id, SeqNr: nr, WndSize: 1 << 20, AckNr: c.lastAck}, data)
	}
	for i := uint16(1); i < 700; i++ {
		deliver(next + i)
	}
	if p := c.makePacket(stState, c.send_id, c.seq_nr, nil); len(p) > maxHeaderSize {
		t.Errorf("a reply of %d bytes", len(p))
	}
	deliver(next)
	if len(c.readBuf) != 700*len(data) {
		t.Errorf("%d of 700 packets kept", len(c.readBuf)/len(data))
	}
	next = c.ack_nr + 1
	for i := uint16(1); i < 1000; i++ {
		deliver(next + i)
	}
	if held := len(c.readBuf) + c.inboundWnd; held > readBufferLen {
		t.Errorf("%d bytes held, more than the peer was offered", held)
	}
}

func TestSendsOnlyWhatThePeerHasRoomFor(t *testing.T) {
	c, _ := quietConn(t)
	mu.Lock()
	defer mu.Unlock()
	fill := func() (sent int) {
		for c.canWrite.IsSet() {
			c.write(stData, c.send_id, make([]byte, maxPayloadSize), c.seq_nr)
			sent++
		}
		return
	}
	state := func(room uint32, ack uint16) {
		c.processDelivery(header{Type: stState, Version: 1, ConnID: c.recv_id, SeqNr: c.ack_nr + 1, WndSize: room, AckNr: ack}, nil)
	}
	c.peerWndSize = 3*maxPayloadSize + 10
	c.updateCanWrite()
	if sent := fill(); sent != 3 {
		t.Errorf("%d packets sent into room for 3", sent)
	}
	state(5*maxPayloadSize, c.lastAck)
	if sent := fill(); sent != 2 {
		t.Errorf("%d packets sent after room for 2 more was offered", sent)
	}
	state(0, c.seq_nr-1)
	if sent := fill(); sent != 1 {
		t.Errorf("%d packets sent to ask for room, want 1", sent)
	}
}

type failingConn struct {
	net.PacketConn
	err atomic.Pointer[error]
}

func (f *failingConn) WriteTo(b []byte, a net.Addr) (int, error) {
	if err := f.err.Load(); err != nil {
		return 0, *err
	}
	return f.PacketConn.WriteTo(b, a)
}

func pair(t *testing.T, wrap func(net.PacketConn) net.PacketConn) (from, to *Conn) {
	t.Helper()
	pc, err := net.ListenPacket("udp4", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	a, err := NewSocketFromPacketConn(wrap(pc))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { a.CloseNow() })
	b, err := NewSocket("udp4", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { b.CloseNow() })
	accepted := make(chan net.Conn, 1)
	go func() {
		c, _ := b.Accept()
		accepted <- c
	}()
	c, err := a.Dial(b.Addr().String())
	if err != nil {
		t.Fatal(err)
	}
	return c.(*Conn), (<-accepted).(*Conn)
}

func TestAShortNetworkFailureDoesNotCloseTheConnection(t *testing.T) {
	var line *failingConn
	from, to := pair(t, func(pc net.PacketConn) net.PacketConn {
		line = &failingConn{PacketConn: pc}
		return line
	})
	var down error = syscall.ENETUNREACH
	line.err.Store(&down)
	if _, err := from.Write([]byte("hello")); err != nil {
		t.Fatalf("one failed send ended the connection: %v", err)
	}
	line.err.Store(nil)
	to.SetReadDeadline(time.Now().Add(10 * time.Second))
	b := make([]byte, 10)
	if n, err := to.Read(b); err != nil || string(b[:n]) != "hello" {
		t.Fatalf("got %q, %v", b[:n], err)
	}
	down = net.ErrClosed
	line.err.Store(&down)
	if _, err := from.Write([]byte("x")); err == nil {
		t.Error("a closed socket still takes data")
	}
}

func TestAResetWithThePeersNumberEndsTheConnection(t *testing.T) {
	c, _ := quietConn(t)
	mu.Lock()
	defer mu.Unlock()
	reset := func(id uint16, from net.Addr) {
		h := header{Type: stReset, Version: 1, ConnID: id}
		b := make([]byte, 0, maxHeaderSize)
		c.socket.handleReceivedPacket(read{b[:h.Marshal(b)], from})
	}
	reset(c.send_id, &net.UDPAddr{IP: net.IPv4(127, 0, 0, 9), Port: 9})
	reset(c.send_id-1, c.remoteSocketAddr)
	reset(c.send_id+2, c.remoteSocketAddr)
	if c.destroyed.IsSet() {
		t.Fatal("a reset for something else ended the connection")
	}
	reset(c.send_id, c.remoteSocketAddr)
	if !c.destroyed.IsSet() {
		t.Error("the peer said the connection is gone, and Yoru keeps it")
	}
}

func TestAnEndedConnectionLeavesNothingBehind(t *testing.T) {
	c, _ := quietConn(t)
	mu.Lock()
	defer mu.Unlock()
	c.write(stData, c.send_id, []byte("x"), c.seq_nr)
	resend := c.unackedSends[0].resendTimer
	c.inbound = make([]recv, 10)
	c.destroy(errors.New("gone"))
	if c.packetReadTimeoutTimer.Stop() || resend.Stop() || c.inbound != nil {
		t.Error("timers or data of an ended connection are kept")
	}
	next, ok := c.socket.ackSyn(syn{seq_nr: 5, conn_id: c.send_id, addr: c.remoteSocketAddr.String()})
	if !ok || next == c {
		t.Fatal("the peer could not connect again")
	}
	c.destroy(errors.New("late timer"))
	c.detach()
	if c.socket.conns[next.connKey] != next {
		t.Error("the old connection removed the new one")
	}
}

func TestAClashingGreetingIsRefused(t *testing.T) {
	c, _ := quietConn(t)
	mu.Lock()
	defer mu.Unlock()
	addr := c.remoteSocketAddr.String()
	ours := c.socket.newConn(c.remoteSocketAddr)
	ours.recv_id, ours.send_id = 500, 501
	if !c.socket.registerConn(500, resolvedAddrStr(addr), ours) {
		t.Fatal("not registered")
	}
	if got, ok := c.socket.ackSyn(syn{seq_nr: 1, conn_id: 499, addr: addr}); ok || got != nil {
		t.Error("a greeting that clashes with a connection Yoru opened was accepted")
	}
	if c.socket.conns[ours.connKey] != ours {
		t.Error("the connection Yoru opened is gone")
	}
}

func TestStrayPacketsGetAFewAnswersOnly(t *testing.T) {
	c, remote := quietConn(t)
	mu.Lock()
	h := header{Type: stData, Version: 1, ConnID: 4000}
	b := make([]byte, 0, maxHeaderSize)
	b = b[:h.Marshal(b)]
	for range 1000 {
		c.socket.handleReceivedPacket(read{b, c.remoteSocketAddr})
	}
	mu.Unlock()
	answers := 0
	in := make([]byte, maxRecvSize)
	for {
		remote.SetReadDeadline(time.Now().Add(300 * time.Millisecond))
		n, _, err := remote.ReadFrom(in)
		if err != nil {
			break
		}
		var h header
		if _, err := h.Unmarshal(in[:n]); err == nil && h.Type == stReset {
			answers++
		}
	}
	if answers == 0 || answers > 200 {
		t.Errorf("1,000 stray packets got %d answers", answers)
	}
}

func TestPickingAConnectionNumber(t *testing.T) {
	c, _ := quietConn(t)
	mu.Lock()
	defer mu.Unlock()
	addr := resolvedAddrStr("127.0.0.1:1")
	for id := range 0x10000 {
		if id%8 != 0 {
			c.socket.conns[connKey{addr, uint16(id)}] = nil
		}
	}
	delete(c.socket.conns, connKey{addr, 4001})
	delete(c.socket.conns, connKey{addr, 4002})
	defer func() {
		for id := range 0x10000 {
			delete(c.socket.conns, connKey{addr, uint16(id)})
		}
	}()
	free := resolvedAddrStr("127.0.0.1:2")
	seen := map[uint16]bool{}
	for range 100 {
		seen[c.socket.newConnID(free)] = true
	}
	if len(seen) < 90 {
		t.Errorf("only %d different numbers in 100", len(seen))
	}
	if got := testing.AllocsPerRun(100, func() { c.socket.newConnID(free) }); got != 0 {
		t.Errorf("picking a number takes %v blocks of memory", got)
	}
	c.socket.newConnID(addr)
}

func TestTheSendWindow(t *testing.T) {
	c, _ := quietConn(t)
	mu.Lock()
	defer mu.Unlock()
	c.latencies = []time.Duration{time.Hour}
	send := func(n int) {
		for range n {
			c.write(stData, c.send_id, make([]byte, maxPayloadSize), c.seq_nr)
		}
	}
	send(1)
	c.ack(c.lastAck + 1)
	c.latencies = []time.Duration{time.Hour}
	if c.sendWindow != startSendWindow {
		t.Errorf("one small answer changed the window to %d", c.sendWindow)
	}
	send(16)
	c.ackTo(c.seq_nr - 1)
	c.latencies = []time.Duration{time.Hour}
	if c.sendWindow <= startSendWindow {
		t.Error("a full window that arrived did not raise it")
	}
	c.sendWindow = 100 * maxPayloadSize
	c.slowDown()
	c.slowDown()
	if c.sendWindow != 80*maxPayloadSize {
		t.Errorf("two losses in one round trip left %d packets, want 80", c.sendWindow/maxPayloadSize)
	}
	send(80)
	c.ackTo(c.seq_nr - 1)
	if c.sendWindow <= 81*maxPayloadSize || c.sendWindow > 84*maxPayloadSize {
		t.Errorf("a round trip after a loss raised it to %d packets, want about 82", c.sendWindow/maxPayloadSize)
	}
	for range 40 {
		c.slowedDown = time.Time{}
		c.slowDown()
	}
	if c.sendWindow != minSendWindow {
		t.Errorf("many losses left %d packets", c.sendWindow/maxPayloadSize)
	}
}

type narrowLine struct {
	net.PacketConn
	rate, room int

	mu            sync.Mutex
	freeAt        time.Time
	sent, dropped int
}

func (l *narrowLine) WriteTo(b []byte, a net.Addr) (int, error) {
	l.mu.Lock()
	defer l.mu.Unlock()
	now := time.Now()
	if l.freeAt.Before(now) {
		l.freeAt = now
	}
	l.sent += len(b)
	waiting := l.freeAt.Sub(now)
	if int(waiting.Seconds()*float64(l.rate)) > l.room {
		l.dropped += len(b)
		return len(b), nil
	}
	l.freeAt = l.freeAt.Add(time.Duration(float64(len(b)) / float64(l.rate) * float64(time.Second)))
	p := bytes.Clone(b)
	time.AfterFunc(l.freeAt.Sub(now), func() { l.PacketConn.WriteTo(p, a) })
	return len(b), nil
}

func TestAnUploadFitsItselfToANarrowLine(t *testing.T) {
	const size, rate = 3 << 20, 1 << 20
	var line *narrowLine
	from, to := pair(t, func(pc net.PacketConn) net.PacketConn {
		line = &narrowLine{PacketConn: pc, rate: rate, room: 100 << 10}
		return line
	})
	start := time.Now()
	go from.Write(make([]byte, size))
	to.SetReadDeadline(time.Now().Add(time.Minute))
	if n, err := io.CopyN(io.Discard, to, size); err != nil {
		t.Fatalf("%d bytes arrived: %v", n, err)
	}
	took := time.Since(start)
	line.mu.Lock()
	defer line.mu.Unlock()
	t.Logf("%d KB in %v; %d KB sent, %d KB of it lost", size>>10, took, line.sent>>10, line.dropped>>10)
	if line.dropped > size/2 {
		t.Errorf("%d KB lost on a line that carries %d KB a second", line.dropped>>10, rate>>10)
	}
	if took > 9*time.Second {
		t.Errorf("3 seconds of data took %v", took)
	}
}
