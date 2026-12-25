package main

import (
	"context"
	"errors"
	"io"
	"log/slog"
	"net"
	"net/http"
	"os"
	"os/signal"
	"path/filepath"
	"slices"
	"strings"
	"sync/atomic"
	"syscall"
	"testing"
	"testing/synctest"
	"time"

	"yoru/internal/config"
	"yoru/internal/proc"
)

func TestOnlyAClickedMacAppStartsACopyOfItself(t *testing.T) {
	const app = "/Applications/Yoru.app/Contents/MacOS/yoru"
	for _, tc := range []struct {
		goos, exe string
		args      []string
		want      bool
	}{
		{"darwin", app, nil, true},
		{"darwin", app, []string{fromAppArg}, false},
		{"darwin", app, []string{"--tray"}, false},
		{"darwin", app, []string{"--wait-for", "42", fromAppArg}, false},
		{"darwin", app, []string{"--no-window"}, false},
		{"darwin", "/Users/me/yoru/yoru", nil, false},
		{"linux", app, nil, false},
		{"windows", `D:\yoru\yoru.exe`, nil, false},
	} {
		if got := opensAsApp(tc.goos, tc.exe, tc.args); got != tc.want {
			t.Errorf("%s %s %v: %v, want %v", tc.goos, tc.exe, tc.args, got, tc.want)
		}
	}
}

func TestOnLinuxAWindowNeedsAScreen(t *testing.T) {
	t.Setenv("DISPLAY", "")
	t.Setenv("WAYLAND_DISPLAY", "")
	if screenHere("linux") || !screenHere("windows") || !screenHere("darwin") {
		t.Error("only a Linux service without a screen has nowhere to open a window")
	}
	t.Setenv("WAYLAND_DISPLAY", "wayland-0")
	if !screenHere("linux") {
		t.Error("a Linux desktop counts as having no screen")
	}
}

func TestStreamIDsNameTheirEpisode(t *testing.T) {
	for id, want := range map[string]struct {
		anime, episode int
		ok             bool
	}{
		"12-3":      {12, 3, true},
		"12-3-fs":   {12, 3, true},
		"-7-12":     {-7, 12, true},
		"154587-28": {154587, 28, true},
		"":          {},
		"12":        {},
		"-12":       {},
		"12-S1":     {},
		"show-3":    {},
		"12-":       {},
	} {
		anime, episode, ok := parseStreamID(id)
		if ok != want.ok || ok && (anime != want.anime || episode != want.episode) {
			t.Errorf("%q = %d, %d, %v; want %+v", id, anime, episode, ok, want)
		}
	}
}

func TestDebounceRunsOnceForManyCalls(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		var runs atomic.Int32
		call := debounce(2*time.Minute, func() { runs.Add(1) })
		for range 10 {
			call()
			time.Sleep(time.Second)
		}
		if n := runs.Load(); n != 0 {
			t.Fatalf("ran %d times while waiting", n)
		}
		time.Sleep(2 * time.Minute)
		synctest.Wait()
		if n := runs.Load(); n != 1 {
			t.Fatalf("ran %d times, want once", n)
		}
		call()
		time.Sleep(3 * time.Minute)
		synctest.Wait()
		if n := runs.Load(); n != 2 {
			t.Fatalf("a later call ran %d times in all, want twice", n)
		}
	})
}

func TestEarlyLinesStayOutOfAnotherCopysLog(t *testing.T) {
	dir := t.TempDir()
	s := &logSink{earlyDir: dir}
	s.Write([]byte("already running\n"))
	s.earlyDir = ""
	s.keepEarly()
	if _, err := os.Stat(filepath.Join(dir, config.Name+".log")); err == nil {
		t.Fatal("the running copy's log was written to")
	}
}

func TestAnAddressThatCannotOpenKeepsTheOldOne(t *testing.T) {
	srv := &http.Server{Handler: http.NotFoundHandler()}
	b := &binder{srv: srv, log: slog.New(slog.NewTextHandler(io.Discard, nil))}
	if err := b.bind("127.0.0.1:0"); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { srv.Close() })
	addr := b.ln.Addr().String()
	_, port, _ := net.SplitHostPort(addr)
	if err := b.bind("192.0.2.1:" + port); err == nil {
		t.Fatal("bound an address this computer doesn't have")
	}
	client := http.Client{Timeout: 5 * time.Second}
	res, err := client.Get("http://" + addr)
	if err != nil {
		t.Fatalf("the old address no longer answers: %v", err)
	}
	res.Body.Close()
}

func TestAStartWaitsForTheCopyThatIsClosing(t *testing.T) {
	path := filepath.Join(t.TempDir(), "yoru.lock")
	held, err := proc.Lock(path)
	if err != nil {
		t.Fatal(err)
	}
	silent := func() bool { return false }

	if unlock, err := lockOrAnswer(t.Context(), path, 600*time.Millisecond, silent); unlock != nil || !errors.Is(err, context.DeadlineExceeded) {
		t.Fatalf("a copy that neither closes nor answers: %v, %v", unlock != nil, err)
	}
	if unlock, err := lockOrAnswer(t.Context(), path, time.Minute, func() bool { return true }); unlock != nil || err != nil {
		t.Fatalf("a running copy was not left alone: %v, %v", unlock != nil, err)
	}

	time.AfterFunc(300*time.Millisecond, held)
	started := time.Now()
	unlock, err := lockOrAnswer(t.Context(), path, time.Minute, silent)
	if err != nil || unlock == nil {
		t.Fatalf("the folder was not taken over once free: %v", err)
	}
	unlock()
	if took := time.Since(started); took > 10*time.Second {
		t.Errorf("took %v to notice the folder is free", took)
	}
}

func TestAnAddressThatCannotOpenIsNamed(t *testing.T) {
	msg := cannotListen(config.Config{Addr: "0.0.0.0"}).Error()
	if !strings.Contains(msg, "0.0.0.0") || !strings.Contains(msg, "config.toml") || strings.Contains(msg, "already running") {
		t.Errorf("message = %q", msg)
	}
}

func TestAClosedTerminalStopsYoruUnlessItIsIgnored(t *testing.T) {
	if !slices.Contains(stopSignals(), os.Signal(syscall.SIGHUP)) {
		t.Error("closing the terminal kills Yoru without a clean stop")
	}
	signal.Ignore(syscall.SIGHUP)
	t.Cleanup(func() { signal.Reset(syscall.SIGHUP) })
	if slices.Contains(stopSignals(), os.Signal(syscall.SIGHUP)) {
		t.Error("nohup no longer keeps Yoru running")
	}
}

func TestNothingListensAgainOnceStopping(t *testing.T) {
	srv := &http.Server{Handler: http.NotFoundHandler()}
	b := &binder{srv: srv, log: slog.New(slog.NewTextHandler(io.Discard, nil))}
	if err := b.bind("127.0.0.1:0"); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { srv.Close() })
	addr := b.ln.Addr().String()
	b.stop()
	if err := b.bind("127.0.0.1:0"); !errors.Is(err, http.ErrServerClosed) {
		t.Fatalf("bound again while stopping: %v", err)
	}
	if b.ln.Addr().String() != addr {
		t.Fatal("the listener was replaced while stopping")
	}
	srv.Close()
	if c, err := net.DialTimeout("tcp", addr, time.Second); err == nil {
		c.Close()
		t.Fatal("still listening after Close")
	}
}
