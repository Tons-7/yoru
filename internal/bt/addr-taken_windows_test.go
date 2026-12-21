package bt

import (
	"errors"
	"fmt"
	"net"
	"os"
	"strconv"
	"testing"

	"github.com/anacrolix/log"
	"golang.org/x/sys/windows"
)

func TestWindowsTakenPortIsRetried(t *testing.T) {
	bind := func(errno windows.Errno) error {
		return fmt.Errorf("subsequent listen: %w", &net.OpError{Op: "listen", Net: "udp4", Err: os.NewSyscallError("bind", errno)})
	}
	for _, errno := range []windows.Errno{windows.WSAEADDRINUSE, windows.WSAEACCES} {
		if !addrTakenOS(bind(errno)) {
			t.Errorf("%v is not taken as a port to retry", errno)
		}
	}
	if addrTakenOS(bind(windows.WSAENETUNREACH)) || addrTakenOS(errors.New("other")) {
		t.Error("an unrelated error is taken as a port to retry")
	}

	held, err := net.ListenPacket("udp4", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	defer held.Close()
	_, err = net.ListenPacket("udp4", held.LocalAddr().String())
	if err == nil || !addrTakenOS(err) {
		t.Errorf("binding a held port: %v; want it retried", err)
	}
}

func TestABlockOfTakenPortsAheadIsJumpedOver(t *testing.T) {
	probe, err := net.Listen("tcp4", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	next := probe.Addr().(*net.TCPAddr).Port + 1
	probe.Close()
	for p := next; p < next+300 && p <= 65535; p++ {
		pc, err := net.ListenPacket("udp4", net.JoinHostPort("127.0.0.1", strconv.Itoa(p)))
		if err == nil {
			t.Cleanup(func() { pc.Close() })
		}
	}
	networks := []network{parseNetworkString("tcp4"), parseNetworkString("udp4")}
	ss, err := listenAll(networks, func(string) string { return "127.0.0.1" }, 0, log.Default)
	if err != nil {
		t.Fatalf("with the UDP ports after the system's next pick taken: %v", err)
	}
	for _, s := range ss {
		s.Close()
	}
}
