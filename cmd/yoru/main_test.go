package main

import (
	"errors"
	"io"
	"log/slog"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"sync/atomic"
	"testing"
	"testing/synctest"
	"time"

	"yoru/internal/config"
)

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
