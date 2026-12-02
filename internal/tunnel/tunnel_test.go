package tunnel

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"os"
	"strings"
	"testing"
	"time"
)

func TestMain(m *testing.M) {
	mode := os.Getenv("FAKE_CLOUDFLARED")
	if mode == "" {
		os.Exit(m.Run())
	}
	if mode == "fail" {
		fmt.Fprintln(os.Stderr, "2026-11-10T10:00:00Z ERR failed to request quick Tunnel: 429 Too Many Requests")
		os.Exit(1)
	}
	if log := os.Getenv("FAKE_CLOUDFLARED_LOG"); log != "" {
		if f, err := os.OpenFile(log, os.O_APPEND|os.O_CREATE|os.O_WRONLY, 0o600); err == nil {
			fmt.Fprintln(f, strings.Join(os.Args[1:], " "))
			f.Close()
		}
	}
	fmt.Fprintln(os.Stderr, "2026-11-10T10:00:00Z INF Requesting new quick Tunnel on trycloudflare.com...")
	if mode == "slow" {
		time.Sleep(time.Minute)
		os.Exit(0)
	}
	fmt.Fprintf(os.Stderr, "2026-11-10T10:00:01Z INF |  https://quiet-river-%d.trycloudflare.com  |\n", os.Getpid())
	fmt.Fprintln(os.Stderr, "2026-11-10T10:00:02Z INF Registered tunnel connection connIndex=0 protocol=quic")
	if mode == "drop" {
		time.Sleep(300 * time.Millisecond)
		fmt.Fprintln(os.Stderr, "2026-11-10T10:00:03Z ERR connection lost")
		os.Exit(1)
	}
	time.Sleep(time.Minute)
	os.Exit(0)
}

func fake(t *testing.T, mode string) *Tunnel {
	t.Helper()
	exe, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	t.Setenv("FAKE_CLOUDFLARED", mode)
	tun := New(func() string { return exe }, slog.New(slog.DiscardHandler))
	t.Cleanup(tun.Close)
	return tun
}

func open(t *testing.T, tun *Tunnel, target string) (string, error) {
	t.Helper()
	ctx, cancel := context.WithTimeout(t.Context(), 20*time.Second)
	defer cancel()
	return tun.Open(ctx, target)
}

func mustOpen(t *testing.T, tun *Tunnel, target string) string {
	t.Helper()
	url, err := open(t, tun, target)
	if err != nil || !strings.HasPrefix(url, "https://quiet-river-") {
		t.Fatalf("url %q, err %v", url, err)
	}
	return url
}

func current(tun *Tunnel) *run {
	tun.mu.Lock()
	defer tun.mu.Unlock()
	return tun.run
}

func ended(t *testing.T, r *run) {
	t.Helper()
	select {
	case <-r.exited:
	case <-time.After(10 * time.Second):
		t.Fatal("cloudflared is still running")
	}
}

func TestOpenReturnsTheAddressOnceConnected(t *testing.T) {
	tun := fake(t, "ok")
	url := mustOpen(t, tun, "http://127.0.0.1:1")
	if again := mustOpen(t, tun, "http://127.0.0.1:1"); again != url {
		t.Fatalf("a second room got %q; want the same tunnel as %q", again, url)
	}
	r := current(tun)
	tun.Close()
	ended(t, r)
	if current(tun) != nil {
		t.Fatal("still open after Close")
	}
}

func TestOpenSaysWhyCloudflaredStopped(t *testing.T) {
	tun := fake(t, "fail")
	_, err := tun.Open(context.Background(), "http://127.0.0.1:1")
	if err == nil || !strings.Contains(err.Error(), "429 Too Many Requests") || strings.Contains(err.Error(), "ERR") {
		t.Fatalf("err = %v; want cloudflared's own reason, without its log prefix", err)
	}
}

func TestAnotherTargetGetsItsOwnTunnel(t *testing.T) {
	log := t.TempDir() + "/args"
	t.Setenv("FAKE_CLOUDFLARED_LOG", log)
	tun := fake(t, "ok")
	first := mustOpen(t, tun, "http://127.0.0.1:1")
	old := current(tun)
	second := mustOpen(t, tun, "http://127.0.0.1:2")
	if first == second {
		t.Fatal("the old tunnel was handed out for another target")
	}
	ended(t, old)
	args, _ := os.ReadFile(log)
	if lines := strings.Split(strings.TrimSpace(string(args)), "\n"); len(lines) != 2 ||
		!strings.HasSuffix(lines[0], "--url http://127.0.0.1:1") || !strings.HasSuffix(lines[1], "--url http://127.0.0.1:2") {
		t.Fatalf("cloudflared ran as %q", args)
	}
}

func TestATunnelThatDroppedIsOpenedAgain(t *testing.T) {
	tun := fake(t, "drop")
	dropped := make(chan struct{}, 4)
	tun.OnDrop(func() { dropped <- struct{}{} })
	first := mustOpen(t, tun, "http://127.0.0.1:1")
	ended(t, current(tun))
	select {
	case <-dropped:
	case <-time.After(5 * time.Second):
		t.Fatal("nobody was told it dropped")
	}
	if second := mustOpen(t, tun, "http://127.0.0.1:1"); second == first {
		t.Fatal("the dead tunnel's address was handed out again")
	}
}

func TestClosingWhileItConnects(t *testing.T) {
	tun := fake(t, "slow")
	dropped := make(chan struct{}, 1)
	tun.OnDrop(func() { dropped <- struct{}{} })
	answer := make(chan error, 1)
	go func() {
		_, err := open(t, tun, "http://127.0.0.1:1")
		answer <- err
	}()
	for deadline := time.Now().Add(5 * time.Second); current(tun) == nil; time.Sleep(10 * time.Millisecond) {
		if time.Now().After(deadline) {
			t.Fatal("cloudflared was never started")
		}
	}
	tun.Close()
	select {
	case err := <-answer:
		if err == nil || errors.Is(err, context.DeadlineExceeded) {
			t.Fatalf("err = %v, want cloudflared's end", err)
		}
	case <-time.After(10 * time.Second):
		t.Fatal("Open hung after Close")
	}
	select {
	case <-dropped:
		t.Fatal("a closed tunnel counted as dropped")
	case <-time.After(100 * time.Millisecond):
	}
	tun.Stop()
	if _, err := open(t, tun, "http://127.0.0.1:1"); err == nil {
		t.Fatal("opened while stopping")
	}
}
