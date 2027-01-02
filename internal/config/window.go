package config

import (
	"cmp"
	"context"
	"fmt"
	"log/slog"
	"os"
	"os/exec"
	"path"
	"path/filepath"
	"runtime"
	"strings"
	"sync"
	"time"

	"yoru/internal/proc"
)

type Window struct {
	Profile string

	Maximized func() bool

	Log *slog.Logger

	Closed func()

	handoff bool

	mu      sync.Mutex
	run     *launched
	opening bool
}

func WindowFolder(profile string) string {
	return (&Window{Profile: profile}).profile()
}

func (w *Window) profile() string {
	home, _ := os.UserHomeDir()
	return snapProfile(findChromium(), cmp.Or(w.Profile, appProfileDir()), home)
}

func snapProfile(browser, profile, home string) string {
	bin, name := path.Split(browser)
	if home == "" || bin != "/snap/bin/" && bin != "/var/lib/snapd/snap/bin/" || !strings.HasPrefix(profile, path.Clean(home)+"/.") {
		return profile
	}
	return path.Join(home, "snap", name, "common", "yoru-window")
}

type launched struct {
	cmd    *exec.Cmd
	exited chan struct{}
}

func OpenApp(ctx context.Context, url, profile string, log *slog.Logger) {
	(&Window{Profile: profile, handoff: true, Log: log}).Open(ctx, url)
}

func (w *Window) Open(ctx context.Context, url string) {
	w.mu.Lock()
	if w.opening {
		w.mu.Unlock()
		return
	}
	w.opening = true
	w.mu.Unlock()
	var up *launched
	defer func() {
		w.mu.Lock()
		w.opening = false
		w.mu.Unlock()
		if up != nil {
			go w.watch(up)
		}
	}()

	select {
	case <-ctx.Done():
		return
	case <-time.After(250 * time.Millisecond):
	}

	if !w.handoff {
		repairStorage(w.profile(), w.log)
	}

	for attempt := range 2 {
		if attempt > 0 {
			select {
			case <-ctx.Done():
				return
			case <-time.After(retryWindowAfter):
			}
		}
		maximized := w.Maximized != nil && w.Maximized()
		l, how := showWindow(ctx, url, w.profile(), maximized, w.handoff)
		w.log("app window", "attempt", attempt+1, "maximized", maximized, "handoff", w.handoff, "outcome", how)
		if l != nil {
			w.mu.Lock()
			if l.cmd != nil || w.run == nil || w.run.cmd == nil {
				w.run = l
			}
			w.mu.Unlock()
			if l.cmd != nil {
				up = l
			}
			return
		}
	}
	err := showTab(url)
	if err == nil {
		w.log("app window didn't stay open; opened the default browser instead")
		return
	}
	w.log("app window didn't stay open, and no browser could be opened", "err", err)
	tell := func() {
		alert("Yoru is running", "Yoru couldn't open a browser. Open this address in one yourself: "+url)
	}
	if w.handoff {
		tell()
		return
	}
	go tell()
}

func (w *Window) watch(l *launched) {
	<-l.exited
	w.mu.Lock()
	mine, opening := w.run == l, w.opening
	if mine {
		w.run = nil
	}
	w.mu.Unlock()
	if !mine {
		return
	}
	if opening {
		w.log("the old app window closed while a new one opens")
		return
	}
	if st := l.cmd.ProcessState; st != nil && !st.Success() {
		w.log("app window's browser stopped; Yoru keeps running", "state", st.String())
		return
	}
	w.log("app window closed")
	if w.Closed != nil {
		w.Closed()
	}
}

func (w *Window) Show(ctx context.Context, url string) {
	w.mu.Lock()
	l := w.run
	w.mu.Unlock()
	if l != nil && l.cmd != nil && l.cmd.Process != nil && toFront(l.cmd.Process.Pid) {
		return
	}
	w.Open(ctx, url)
}

func (w *Window) log(msg string, args ...any) {
	if w.Log != nil {
		w.Log.Info(msg, args...)
	}
}

func (w *Window) Close() {
	w.mu.Lock()
	l := w.run
	w.run = nil
	w.mu.Unlock()
	if l == nil || l.cmd == nil || l.cmd.Process == nil {
		return
	}
	if askClose(l.cmd.Process.Pid) {
		select {
		case <-l.exited:
			return
		case <-time.After(closeGently):
		}
	}
	l.cmd.Process.Kill()
	select {
	case <-l.exited:
	case <-time.After(3 * time.Second):
	}
}

const retryWindowAfter = 1500 * time.Millisecond

var closeGently = 3 * time.Second

var (
	showWindow = appWindow
	showTab    = OpenLink
	alert      = proc.Alert
	hasWindow  = windowShown
)

func appWindow(ctx context.Context, url, profile string, maximized, handoff bool) (*launched, string) {
	browser := findChromium()
	if browser == "" {
		return nil, "no Chromium browser found"
	}

	cmd := exec.Command(browser, windowArgs(url, profile, maximized)...)
	if err := cmd.Start(); err != nil {
		return nil, fmt.Sprintf("%s didn't start: %v", browser, err)
	}
	return firstSeconds(ctx, cmd, browser, handoff)
}

func firstSeconds(ctx context.Context, cmd *exec.Cmd, browser string, handoff bool) (*launched, string) {
	started := time.Now()

	exited := make(chan struct{})
	go func() {
		cmd.Wait()
		close(exited)
	}()

	up := time.After(3 * time.Second)
	look := time.NewTicker(100 * time.Millisecond)
	defer look.Stop()
	shown := false
	for {
		select {
		case <-exited:
			how := fmt.Sprintf("%s exited after %d ms with %s", browser, time.Since(started).Milliseconds(), cmd.ProcessState)
			if shown && cmd.ProcessState.Success() {
				return &launched{cmd: cmd, exited: exited}, how + ", its window closed"
			}
			if (runtime.GOOS != "windows" || handoff) && cmd.ProcessState.Success() {
				return &launched{}, how + ", handing the window to the one running"
			}
			return nil, how
		case <-ctx.Done():
			cmd.Process.Kill()
			return &launched{}, browser + " closed: Yoru is stopping"
		case <-look.C:
			shown = shown || hasWindow(cmd.Process.Pid)
		case <-up:
			return &launched{cmd: cmd, exited: exited}, browser + " up"
		}
	}
}

func windowArgs(url, profile string, maximized bool) []string {
	start := "--start-fullscreen"
	if maximized {
		start = "--start-maximized"
	}
	return []string{
		"--app=" + url + "/?window=1",
		"--user-data-dir=" + profile,
		start,
		"--no-first-run",
		"--no-default-browser-check",
		"--force-high-performance-gpu",
		"--disk-cache-size=157286400",
	}
}

func findChromium() string {
	var candidates []string

	switch runtime.GOOS {
	case "windows":
		candidates = []string{
			`C:\Program Files\BraveSoftware\Brave-Browser\Application\brave.exe`,
			`C:\Program Files (x86)\BraveSoftware\Brave-Browser\Application\brave.exe`,
			`C:\Program Files\Google\Chrome\Application\chrome.exe`,
			`C:\Program Files (x86)\Google\Chrome\Application\chrome.exe`,
			`C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe`,
			`C:\Program Files\Microsoft\Edge\Application\msedge.exe`,
		}
	case "darwin":
		home, _ := os.UserHomeDir()
		for _, apps := range []string{"/Applications", filepath.Join(home, "Applications")} {
			for _, app := range []string{"Google Chrome", "Microsoft Edge", "Brave Browser", "Chromium"} {
				candidates = append(candidates, filepath.Join(apps, app+".app", "Contents", "MacOS", app))
			}
		}
	default:
		for _, name := range []string{"google-chrome", "google-chrome-stable", "chromium", "chromium-browser",
			"microsoft-edge", "microsoft-edge-stable", "brave-browser", "brave-browser-stable", "brave"} {
			if path, err := exec.LookPath(name); err == nil {
				return path
			}
		}
		return ""
	}

	for _, path := range candidates {
		if exists(path) {
			return path
		}
	}
	return ""
}
