package player

import (
	"encoding/json"
	"io"
	"log/slog"
	"net"
	"net/http"
	"net/http/httptest"
	"os"
	"os/exec"
	"slices"
	"sync"
	"testing"
	"time"
)

func TestVLCStandIn(t *testing.T) {
	if os.Getenv("YORU_VLC_STAND_IN") != "1" {
		t.Skip("only as the stand-in process")
	}
	time.Sleep(time.Minute)
}

type fakeVLC struct {
	mu     sync.Mutex
	script []vlcStatus
	seeks  []string
	delays []string
	noAuth bool
}

func (f *fakeVLC) handler(w http.ResponseWriter, r *http.Request) {
	f.mu.Lock()
	defer f.mu.Unlock()
	if _, pw, ok := r.BasicAuth(); !ok || pw != "pw" {
		f.noAuth = true
		http.Error(w, "no", http.StatusUnauthorized)
		return
	}
	if r.URL.Query().Get("command") == "seek" {
		f.seeks = append(f.seeks, r.URL.Query().Get("val"))
		io.WriteString(w, "{}")
		return
	}
	if r.URL.Query().Get("command") == "subdelay" {
		f.delays = append(f.delays, r.URL.Query().Get("val"))
		io.WriteString(w, "{}")
		return
	}
	st := f.script[0]
	if len(f.script) > 1 {
		f.script = f.script[1:]
	}
	json.NewEncoder(w).Encode(st)
}

func watched(t *testing.T, opts Options, script ...vlcStatus) ([]Event, *fakeVLC, *exec.Cmd) {
	t.Helper()
	fake := &fakeVLC{script: script}
	srv := httptest.NewServer(http.HandlerFunc(fake.handler))
	t.Cleanup(srv.Close)

	cmd := exec.Command(os.Args[0], "-test.run=^TestVLCStandIn$")
	cmd.Env = append(os.Environ(), "YORU_VLC_STAND_IN=1")
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { cmd.Process.Kill() })

	v := NewVLC(at(""), slog.New(slog.NewTextHandler(io.Discard, nil)))
	events := make(chan Event, 64)
	v.cmd = cmd
	go v.watch(cmd, control{port: srv.Listener.Addr().(*net.TCPAddr).Port, password: "pw"}, opts, events)

	var got []Event
	deadline := time.After(20 * time.Second)
	for {
		select {
		case e, open := <-events:
			if !open {
				return got, fake, cmd
			}
			got = append(got, e)
		case <-deadline:
			t.Fatalf("VLC was never let go; events so far: %+v", got)
		}
	}
}

func last(events []Event, kind EventKind) (Event, bool) {
	for _, e := range slices.Backward(events) {
		if e.Kind == kind {
			return e, true
		}
	}
	return Event{}, false
}

func TestVLCReachingTheEndIsReportedAsTheEnd(t *testing.T) {
	events, fake, _ := watched(t, Options{},
		vlcStatus{State: "playing", Time: 10, Length: 100},
		vlcStatus{State: "paused", Time: 11, Length: 100},
		vlcStatus{State: "playing", Time: 98, Length: 100, Position: 0.985},
		vlcStatus{State: "stopped"},
	)

	end, ok := last(events, EventEnd)
	if !ok || end.Reason != "eof" || end.Position != 98.5 || end.Duration != 100 {
		t.Fatalf("end = %+v (found %v), want eof at 98.5 of 100", end, ok)
	}
	if _, exited := last(events, EventExit); exited {
		t.Error("the end was reported a second time as the player being closed")
	}
	var pauses []bool
	for _, e := range events {
		if e.Kind == EventPause {
			pauses = append(pauses, e.Paused)
		}
	}
	if len(pauses) != 2 || !pauses[0] || pauses[1] {
		t.Errorf("pause events = %v, want paused then resumed", pauses)
	}
	if fake.noAuth {
		t.Error("a request went out without the interface password")
	}
}

func TestTheKeptSubtitleDelayReachesThePlayers(t *testing.T) {
	_, fake, _ := watched(t, Options{SubDelay: -1.5},
		vlcStatus{State: "playing"},
		vlcStatus{State: "playing", Time: 10, Length: 100},
		vlcStatus{State: "playing", Time: 11, Length: 100},
		vlcStatus{State: "stopped"},
	)
	if !slices.Equal(fake.delays, []string{"-1.500"}) {
		t.Errorf("VLC was told %v, want the delay once", fake.delays)
	}
	if _, args := playStandIn(t, standIn(t), Options{URL: "x.mkv", SubDelay: -1.5}); !slices.Contains(args, "--sub-delay=-1.500") {
		t.Errorf("mpv got %q without the delay", args)
	}
}

func TestAVideoDroppedIntoVLCIsNotTheEpisode(t *testing.T) {
	playing := func(at float64, file string) vlcStatus {
		return vlcStatus{State: "playing", Time: at, Length: 100, Information: json.RawMessage(file)}
	}
	episode, other := `{"category":{"meta":{"filename":"stream?token=abc"}}}`, `{"category":{"meta":{"filename":"holiday.mkv"}}}`
	fake := &fakeVLC{script: []vlcStatus{playing(97, episode), playing(98, `{"category":[]}`), playing(99, episode), playing(12, other)}}
	srv := httptest.NewServer(http.HandlerFunc(fake.handler))
	t.Cleanup(srv.Close)
	cmd := exec.Command(os.Args[0], "-test.run=^TestVLCStandIn$")
	cmd.Env = append(os.Environ(), "YORU_VLC_STAND_IN=1")
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { cmd.Process.Kill() })
	v := NewVLC(at(""), discardLog())
	events := make(chan Event, 64)
	v.cmd = cmd
	opts := Options{AutoSkip: true, SkipRanges: []SkipRange{{Kind: "op", Start: 10, End: 40}}}
	go v.watch(cmd, control{port: srv.Listener.Addr().(*net.TCPAddr).Port, password: "pw"}, opts, events)

	var got []Event
	limit := time.After(20 * time.Second)
	for len(got) == 0 || got[len(got)-1].Kind != EventEnd {
		select {
		case e := <-events:
			got = append(got, e)
		case <-limit:
			t.Fatalf("the episode never ended; events %+v", got)
		}
	}
	if end := got[len(got)-1]; end.Reason != "stop" || end.Position != 99 {
		t.Errorf("end = %+v, want a stop at 99", end)
	}
	if at := positions(got); !slices.Equal(at, []float64{97, 98, 99}) {
		t.Errorf("positions %v, want only the episode's own", at)
	}
	select {
	case e, open := <-events:
		t.Errorf("VLC was closed under the other video, or it was followed: %+v (open %v)", e, open)
	case <-time.After(2500 * time.Millisecond):
	}
	fake.mu.Lock()
	defer fake.mu.Unlock()
	if len(fake.seeks) != 0 {
		t.Errorf("the other video was moved to %v", fake.seeks)
	}
}

func TestVLCStoppedPartWayIsNotTheEnd(t *testing.T) {
	events, _, _ := watched(t, Options{},
		vlcStatus{State: "stopped"},
		vlcStatus{State: "playing", Time: 40, Length: 100},
		vlcStatus{State: "stopped"},
	)
	end, ok := last(events, EventEnd)
	if !ok || end.Reason != "stop" || end.Position != 40 {
		t.Fatalf("end = %+v (found %v), want a stop at 40", end, ok)
	}
}

func TestVLCClosedByTheViewerReportsWhereItWas(t *testing.T) {
	fake := &fakeVLC{script: []vlcStatus{{State: "playing", Time: 25, Length: 100}}}
	srv := httptest.NewServer(http.HandlerFunc(fake.handler))
	t.Cleanup(srv.Close)

	cmd := exec.Command(os.Args[0], "-test.run=^TestVLCStandIn$")
	cmd.Env = append(os.Environ(), "YORU_VLC_STAND_IN=1")
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	v := NewVLC(at(""), slog.New(slog.NewTextHandler(io.Discard, nil)))
	events := make(chan Event, 64)
	v.cmd = cmd
	go v.watch(cmd, control{port: srv.Listener.Addr().(*net.TCPAddr).Port, password: "pw"}, Options{}, events)

	t.Cleanup(func() { cmd.Process.Kill() })
	var exit Event
	limit := time.After(20 * time.Second)
	for open := true; open; {
		select {
		case e, ok := <-events:
			if open = ok; !ok {
				break
			}
			if e.Kind == EventPosition {
				cmd.Process.Kill()
			}
			exit = e
		case <-limit:
			t.Fatalf("still waiting for the exit after %+v", exit)
		}
	}
	if exit.Kind != EventExit || exit.Position != 25 || exit.Duration != 100 {
		t.Fatalf("last event = %+v, want an exit at 25 of 100", exit)
	}
	if v.Running() {
		t.Error("VLC is still counted as running after it was closed")
	}
}

func TestVLCAutoSkipSeeksPastTheOpeningOnce(t *testing.T) {
	opts := Options{AutoSkip: true, SkipRanges: []SkipRange{{Kind: "op", Start: 10, End: 40}}}
	_, fake, _ := watched(t, opts,
		vlcStatus{State: "playing", Time: 5, Length: 100},
		vlcStatus{State: "playing", Time: 12, Length: 100},
		vlcStatus{State: "playing", Time: 13, Length: 100},
		vlcStatus{State: "playing", Time: 41, Length: 100},
		vlcStatus{State: "stopped"},
	)
	fake.mu.Lock()
	defer fake.mu.Unlock()
	if len(fake.seeks) != 1 || fake.seeks[0] != "40" {
		t.Fatalf("seeks = %v, want one to 40", fake.seeks)
	}
}

func TestVLCSkipsPastAFractionalEnd(t *testing.T) {
	opts := Options{AutoSkip: true, SkipRanges: []SkipRange{{Kind: "op", Start: 10, End: 40.2}}}
	_, fake, _ := watched(t, opts,
		vlcStatus{State: "playing", Time: 12, Length: 100},
		vlcStatus{State: "playing", Time: 41, Length: 100},
		vlcStatus{State: "stopped"},
	)
	fake.mu.Lock()
	defer fake.mu.Unlock()
	if len(fake.seeks) != 1 || fake.seeks[0] != "41" {
		t.Fatalf("seeks = %v, want one to 41, past the end", fake.seeks)
	}
}

func discardLog() *slog.Logger { return slog.New(slog.NewTextHandler(io.Discard, nil)) }

func TestVLCSkippedEndingIsTheEnd(t *testing.T) {
	got, fake, _ := watched(t, Options{AutoSkip: true, SkipRanges: []SkipRange{{Kind: "ed", Start: 1290, End: 1419}}},
		vlcStatus{State: "playing", Time: 1300, Length: 1420},
		vlcStatus{State: "stopped"})
	var end *Event
	for i := range got {
		if got[i].Kind == EventEnd {
			end = &got[i]
		}
	}
	if end == nil || end.Reason != "eof" || end.Position != 1419 {
		t.Fatalf("end = %+v, want eof at 1419", end)
	}
	if len(fake.seeks) != 1 || fake.seeks[0] != "1419" {
		t.Fatalf("seeks = %v, want one to 1419", fake.seeks)
	}
}

func positions(events []Event) (out []float64) {
	for _, e := range events {
		if e.Kind == EventPosition {
			out = append(out, e.Position)
		}
	}
	return out
}

func TestVLCStillOpeningReportsNoPosition(t *testing.T) {
	events, _, _ := watched(t, Options{StartAt: 2400},
		vlcStatus{State: "playing"},
		vlcStatus{State: "playing", Length: 7000},
		vlcStatus{State: "stopped"})
	if got := positions(events); len(got) != 0 {
		t.Errorf("positions %v while VLC was still opening", got)
	}
	if end, _ := last(events, EventEnd); end.Position != 0 || end.Reason != "stop" {
		t.Errorf("end = %+v, want a stop with no position", end)
	}
}

func TestVLCPausedReportsItsPlaceOnce(t *testing.T) {
	events, _, _ := watched(t, Options{},
		vlcStatus{State: "playing", Time: 10, Length: 100},
		vlcStatus{State: "paused", Time: 11, Length: 100},
		vlcStatus{State: "paused", Time: 11, Length: 100},
		vlcStatus{State: "paused", Time: 11, Length: 100},
		vlcStatus{State: "stopped"})
	if got := positions(events); !slices.Equal(got, []float64{10, 11}) {
		t.Errorf("positions %v, want each place once", got)
	}
}

func TestVLCSaysWhenItCannotOpenTheEpisode(t *testing.T) {
	was := vlcOpens
	vlcOpens = 2
	t.Cleanup(func() { vlcOpens = was })
	for name, script := range map[string][]vlcStatus{
		"never started":     {{State: "stopped"}},
		"tried and gave up": {{State: "playing"}, {State: "stopped"}},
	} {
		events, _, _ := watched(t, Options{}, script...)
		if end, ok := last(events, EventEnd); !ok || end.Reason != "error" {
			t.Errorf("%s: end = %+v (found %v), want an error", name, end, ok)
		}
	}
}

func TestVLCThatQuitsAtOnceSaysSo(t *testing.T) {
	v := NewVLC(at(os.Args[0]), discardLog())
	if err := v.Play(t.Context(), Options{URL: "x"}); err != nil {
		t.Fatal(err)
	}
	var got []Event
	for e := range v.Events() {
		got = append(got, e)
	}
	if len(got) != 1 || got[0].Kind != EventExit || got[0].Reason != "error" {
		t.Errorf("events %+v, want an exit that says it failed", got)
	}
}

func TestVLCTakesSkipsFoundWhilePlaying(t *testing.T) {
	v := NewVLC(at(""), discardLog())
	cmd, other := &exec.Cmd{}, &exec.Cmd{}
	v.cmd = cmd
	opts := Options{AutoSkip: true, SkipRanges: []SkipRange{{Kind: "op"}}}
	if got := v.skipsFor(cmd, opts); len(got) != 1 || got[0].Kind != "op" {
		t.Fatalf("at first %v", got)
	}
	v.SetSkipRanges([]SkipRange{{Kind: "op"}, {Kind: "ed"}})
	if got := v.skipsFor(cmd, opts); len(got) != 2 {
		t.Errorf("after the finder %v", got)
	}
	if got := v.skipsFor(other, Options{}); len(got) != 0 {
		t.Errorf("an older VLC took them too: %v", got)
	}
}

func TestVLCsWindowIsKeptForTheNextEpisode(t *testing.T) {
	v := NewVLC(at(""), discardLog())
	v.cmd = &exec.Cmd{}
	v.keepWindow(v.cmd, vlcStatus{Rate: 1.25, Fullscreen: json.RawMessage("true")})
	if !slices.Equal(v.window, []string{"--fullscreen", "--rate=1.250"}) {
		t.Errorf("kept %q", v.window)
	}
	v.keepWindow(v.cmd, vlcStatus{Rate: 1, Fullscreen: json.RawMessage("0")})
	if len(v.window) != 0 {
		t.Errorf("an ordinary window kept %q", v.window)
	}
}
