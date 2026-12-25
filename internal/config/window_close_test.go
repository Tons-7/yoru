package config

import (
	"context"
	"errors"
	"os"
	"os/exec"
	"strings"
	"sync/atomic"
	"testing"
	"time"
)

func TestAnOldWindowEndingWhileANewOneOpensIsNotAClose(t *testing.T) {
	old := browserFor(t, 500*time.Millisecond)
	next := browserFor(t, time.Minute)
	var opened atomic.Int32
	stubWindow(t, func(context.Context, string) *launched {
		if opened.Add(1) == 1 {
			return old
		}
		<-old.exited
		time.Sleep(200 * time.Millisecond)
		return next
	})
	var closed atomic.Bool
	w := &Window{Closed: func() { closed.Store(true) }}
	w.Open(context.Background(), "http://x")
	w.Open(context.Background(), "http://x")
	if closed.Load() {
		t.Error("the old window ending while a new one opened was taken as closing Yoru")
	}
	w.Close()
}

func TestAWindowClosedInItsFirstSecondsIsAClose(t *testing.T) {
	was := hasWindow
	t.Cleanup(func() { hasWindow = was })

	run := func(shown bool) *launched {
		hasWindow = func(int) bool { return shown }
		cmd := exec.Command(os.Args[0], "-test.run=^TestSleeper$")
		cmd.Env = append(os.Environ(), "YORU_SLEEPER=500ms")
		if err := cmd.Start(); err != nil {
			t.Fatal(err)
		}
		l, _ := firstSeconds(context.Background(), cmd, "browser", false)
		return l
	}
	if l := run(true); l == nil || l.cmd == nil {
		t.Errorf("a window that was shown and closed gave %+v, want a close", l)
	}
	if l := run(false); l != nil && l.cmd != nil {
		t.Error("a start that showed no window was taken as a close")
	}
}

func TestNoBrowserAtAllIsTold(t *testing.T) {
	stubWindow(t, func(context.Context, string) *launched { return nil })
	showTab = func(string) error { return errors.New("xdg-open: executable file not found") }
	was := alert
	t.Cleanup(func() { alert = was })
	told := make(chan string, 1)
	alert = func(_, text string) { told <- text }
	(&Window{}).Open(context.Background(), "http://localhost:4321")
	select {
	case text := <-told:
		if !strings.Contains(text, "http://localhost:4321") {
			t.Errorf("the message names no address: %q", text)
		}
	case <-time.After(5 * time.Second):
		t.Fatal("nobody was told that no browser opened")
	}
}
