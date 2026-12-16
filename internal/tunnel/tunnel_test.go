package tunnel

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"os"
	"slices"
	"strings"
	"sync"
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
	if mode == "quic" && !slices.Contains(os.Args, "http2") {
		fmt.Fprintln(os.Stderr, `2026-11-10T10:00:07Z ERR Failed to dial a quic connection error="failed to dial to edge with quic: timeout: handshake did not complete in time" connIndex=0 event=0 ip=198.41.192.7`)
		fmt.Fprintln(os.Stderr, "2026-11-10T10:00:07Z INF Retrying connection in up to 2s connIndex=0 event=0 ip=198.41.192.7")
		time.Sleep(time.Minute)
		os.Exit(0)
	}
	fmt.Fprintln(os.Stderr, "2026-11-10T10:00:02Z INF Registered tunnel connection connIndex=0 protocol=quic")
	switch mode {
	case "drop":
		time.Sleep(300 * time.Millisecond)
		fmt.Fprintln(os.Stderr, "2026-11-10T10:00:03Z ERR connection lost")
		os.Exit(1)
	case "lost", "blip":
		fmt.Fprintln(os.Stderr, "2026-11-10T10:00:02Z INF Registered tunnel connection connIndex=1 protocol=quic")
		time.Sleep(300 * time.Millisecond)
		fmt.Fprintln(os.Stderr, "2026-11-10T10:00:03Z INF Unregistered tunnel connection connIndex=0 event=0 ip=198.41.192.7")
		fmt.Fprintln(os.Stderr, `2026-11-10T10:00:03Z ERR Connection terminated error="timeout: no recent network activity" connIndex=1`)
		if mode == "blip" {
			time.Sleep(100 * time.Millisecond)
			fmt.Fprintln(os.Stderr, "2026-11-10T10:00:04Z INF Registered tunnel connection connIndex=1 protocol=quic")
		}
	}
	time.Sleep(time.Minute)
	os.Exit(0)
}

type lockedBuffer struct {
	mu  sync.Mutex
	buf strings.Builder
}

func (b *lockedBuffer) Write(p []byte) (int, error) {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.buf.Write(p)
}

func (b *lockedBuffer) String() string {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.buf.String()
}

func shorten(t *testing.T, v *time.Duration, to time.Duration) {
	t.Helper()
	was := *v
	*v = to
	t.Cleanup(func() { *v = was })
}

func ranAs(t *testing.T, log string) []string {
	t.Helper()
	args, _ := os.ReadFile(log)
	return strings.Split(strings.TrimSpace(string(args)), "\n")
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

func TestQUICTroubleSwitchesToTCP(t *testing.T) {
	log := t.TempDir() + "/args"
	t.Setenv("FAKE_CLOUDFLARED_LOG", log)
	tun := fake(t, "quic")
	began := time.Now()
	mustOpen(t, tun, "http://127.0.0.1:1")
	if waited := time.Since(began); waited > 10*time.Second {
		t.Fatalf("took %v; it should switch as soon as QUIC fails", waited)
	}
	if runs := ranAs(t, log); len(runs) != 2 || strings.Contains(runs[0], "--protocol") || !strings.Contains(runs[1], "--protocol http2") {
		t.Fatalf("cloudflared ran as %q; want QUIC first, then TCP", runs)
	}
	tun.Close()
	mustOpen(t, tun, "http://127.0.0.1:1")
	if runs := ranAs(t, log); len(runs) != 3 || !strings.Contains(runs[2], "--protocol http2") {
		t.Fatalf("cloudflared ran as %q; the next tunnel should start on TCP", runs)
	}
}

func TestRoomsOpeningTogetherAllGetTheTCPTunnel(t *testing.T) {
	tun := fake(t, "quic")
	type answer struct {
		url string
		err error
	}
	answers := make(chan answer, 6)
	for range 6 {
		go func() {
			url, err := open(t, tun, "http://127.0.0.1:1")
			answers <- answer{url, err}
		}()
	}
	var first string
	for range 6 {
		a := <-answers
		if a.err != nil {
			t.Fatalf("a room waiting on the same tunnel failed: %v", a.err)
		}
		if first == "" {
			first = a.url
		}
		if a.url != first {
			t.Fatalf("rooms got %q and %q; want one tunnel", first, a.url)
		}
	}
}

func TestClosingRightAfterACutDoesNotReopen(t *testing.T) {
	tun := fake(t, "ok")
	dropped := make(chan struct{}, 4)
	tun.OnDrop(func() { dropped <- struct{}{} })
	mustOpen(t, tun, "http://127.0.0.1:1")
	r := current(tun)
	r.lose()
	tun.Close()
	ended(t, r)
	select {
	case <-dropped:
		t.Fatal("a tunnel closed on purpose was opened again")
	case <-time.After(300 * time.Millisecond):
	}
}

func TestATunnelCutOffFromCloudflareIsOpenedAgain(t *testing.T) {
	shorten(t, &lostWait, 200*time.Millisecond)
	tun := fake(t, "lost")
	dropped := make(chan struct{}, 4)
	tun.OnDrop(func() { dropped <- struct{}{} })
	mustOpen(t, tun, "http://127.0.0.1:1")
	r := current(tun)
	select {
	case <-dropped:
	case <-time.After(5 * time.Second):
		t.Fatal("a tunnel with no connection left was kept")
	}
	ended(t, r)
}

func TestABriefCutKeepsTheTunnel(t *testing.T) {
	shorten(t, &lostWait, time.Second)
	tun := fake(t, "blip")
	dropped := make(chan struct{}, 4)
	tun.OnDrop(func() { dropped <- struct{}{} })
	mustOpen(t, tun, "http://127.0.0.1:1")
	r := current(tun)
	select {
	case <-dropped:
		t.Fatal("a tunnel that reconnected was replaced")
	case <-time.After(2 * time.Second):
	}
	if r.over() {
		t.Fatal("cloudflared was stopped after it reconnected")
	}
}

func TestNoAnswerLogsWhatCloudflaredSaid(t *testing.T) {
	shorten(t, &openWait, 300*time.Millisecond)
	tun := fake(t, "slow")
	var said lockedBuffer
	tun.log = slog.New(slog.NewTextHandler(&said, nil))
	_, err := tun.Open(context.Background(), "http://127.0.0.1:1")
	if !errors.Is(err, errNoAnswer) {
		t.Fatalf("err = %v, want %v", err, errNoAnswer)
	}
	if !strings.Contains(said.String(), "Requesting new quick Tunnel") {
		t.Fatalf("the log doesn't say what cloudflared said: %s", said.String())
	}
	if current(tun) != nil {
		t.Fatal("a tunnel that never opened was kept")
	}
}
