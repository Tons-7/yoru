package engine

import (
	"io"
	"log/slog"
	"net"
	"testing"

	"yoru/internal/bt"
)

func TestTheEngineSaysWhichPortItReallyUses(t *testing.T) {
	taken := freePort()
	tcp, err := net.ListenTCP("tcp4", &net.TCPAddr{IP: net.IPv4(127, 0, 0, 1), Port: taken})
	if err != nil {
		t.Fatal(err)
	}
	defer tcp.Close()
	e, err := New(Options{CacheDir: t.TempDir(), SessionDir: t.TempDir(), ListenPort: taken}, slog.New(slog.NewTextHandler(io.Discard, nil)))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(e.Stop)
	if n := e.Network(); n.Port != 0 {
		t.Errorf("before it starts it names port %d", n.Port)
	}
	first := true
	e.configure = func(cfg *bt.ClientConfig) {
		port := cfg.ListenPort
		quietConfig(cfg)
		if first {
			cfg.ListenPort, first = port, false
		}
	}
	if _, err := e.Client().Live(ctx(t)); err != nil {
		t.Fatal(err)
	}
	if n := e.Network(); n.Port == 0 || n.Port == taken || n.Port != e.cl.LocalPort() {
		t.Errorf("port %d is taken; the engine says it uses %d", taken, n.Port)
	}
}
