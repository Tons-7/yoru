package player

import (
	"context"
	"io"
	"log/slog"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func at(path string) func() string { return func() string { return path } }

func TestAPlayerInstalledLaterIsFound(t *testing.T) {
	path := ""
	find := func() string { return path }
	mpv, vlc := New(find, "sock", discardLog()), NewVLC(find, discardLog())
	mpv.options, mpv.profiles = " --sub-outline-color ", "gpu-hq"
	mpv.listed = "an older mpv"

	path = filepath.Join(t.TempDir(), "player.exe")
	if err := os.WriteFile(path, []byte("not a program"), 0o644); err != nil {
		t.Fatal(err)
	}
	for name, play := range map[string]func(context.Context, Options) error{"mpv": mpv.Play, "VLC": vlc.Play} {
		if err := play(t.Context(), Options{URL: "x"}); err == nil || !strings.HasPrefix(err.Error(), "start "+name) {
			t.Errorf("%s installed after the start was not tried: %v", name, err)
		}
	}
	if mpv.takes("sub-outline-color") || mpv.profile("gpu-hq") != "" {
		t.Error("another mpv answers with what the older one can do")
	}
}

func TestEachLaunchGetsItsOwnSocket(t *testing.T) {
	a, b := uniqueSocket(`\\.\pipe\yoru-mpv`, 1), uniqueSocket(`\\.\pipe\yoru-mpv`, 2)
	if a == b || !strings.HasPrefix(a, `\\.\pipe\yoru-mpv-`) {
		t.Fatalf("pipes %q and %q", a, b)
	}
	u := uniqueSocket("/tmp/yoru-mpv.sock", 3)
	if !strings.HasPrefix(u, "/tmp/yoru-mpv-") || !strings.HasSuffix(u, "-3.sock") {
		t.Fatalf("unix socket %q", u)
	}

	m := New(at(filepath.Join(t.TempDir(), "missing-mpv")), "", slog.New(slog.NewTextHandler(io.Discard, nil)))
	first := m.socket
	m.Play(context.Background(), Options{URL: "x"})
	second := m.socket
	m.Play(context.Background(), Options{URL: "x"})
	if second == first || m.socket == second {
		t.Fatalf("sockets %q, %q, %q: not one per launch", first, second, m.socket)
	}
}
