package player

import (
	"encoding/json"
	"io"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"yoru/internal/transcode"
)

const (
	standInArgs   = "YORU_MPV_STAND_IN"
	standInScript = "YORU_MPV_SCRIPT"
)

func TestMain(m *testing.M) {
	if file := os.Getenv(standInArgs); file != "" {
		mpvStandIn(file)
		return
	}
	os.Exit(m.Run())
}

func mpvStandIn(file string) {
	args := os.Args[1:]
	socket, ok := strings.CutPrefix(args[0], "--input-ipc-server=")
	if !ok {
		return
	}
	raw, _ := json.Marshal(args)
	os.WriteFile(file, raw, 0o644)
	l, err := listenIPC(socket)
	if err != nil {
		os.Exit(3)
	}
	conn, err := l.Accept()
	if err != nil {
		os.Exit(3)
	}
	go io.Copy(io.Discard, conn)
	io.WriteString(conn, os.Getenv(standInScript)+"\n")
	time.Sleep(300 * time.Millisecond)
}

func playStandIn(t *testing.T, m *MPV, opts Options, script ...string) ([]Event, []string) {
	t.Helper()
	file := filepath.Join(t.TempDir(), "args.json")
	t.Setenv(standInArgs, file)
	t.Setenv(standInScript, strings.Join(script, "\n"))
	if err := m.Play(t.Context(), opts); err != nil {
		t.Fatal(err)
	}
	var got []Event
	limit := time.After(20 * time.Second)
	for {
		select {
		case e := <-m.Events():
			got = append(got, e)
			if e.Kind == EventExit {
				var args []string
				raw, _ := os.ReadFile(file)
				json.Unmarshal(raw, &args)
				return got, args
			}
		case <-limit:
			t.Fatalf("the stand-in never left; events %+v", got)
		}
	}
}

func standIn(t *testing.T) *MPV {
	m := New(at(os.Args[0]), socketName(t.Name()), discardLog())
	t.Cleanup(m.Stop)
	return m
}

func TestMPVSaysWhenItCannotOpenTheEpisode(t *testing.T) {
	got, _ := playStandIn(t, standIn(t), Options{URL: "gone.mkv"},
		`{"event":"end-file","reason":"error","file_error":"loading failed"}`)
	end, ok := last(got, EventEnd)
	if !ok || end.Reason != "error" || end.Position != 0 {
		t.Fatalf("end = %+v (found %v), want an error", end, ok)
	}
}

func TestMPVEndsWhereItSkippedTo(t *testing.T) {
	opts := Options{URL: "x.mkv", AutoSkip: true, SkipRanges: []SkipRange{{Kind: "ed", Start: 1300, End: 1415}}}
	got, _ := playStandIn(t, standIn(t), opts,
		`{"event":"property-change","name":"duration","data":1420}`,
		`{"event":"property-change","name":"time-pos","data":1301}`,
		`{"event":"end-file","reason":"eof"}`)
	if end, _ := last(got, EventEnd); end.Position != 1415 || end.Duration != 1420 {
		t.Fatalf("end = %+v, want the skip's target 1415 of 1420", end)
	}
}

func TestAVideoDroppedIntoMPVIsNotTheEpisode(t *testing.T) {
	opts := Options{URL: "x.mkv", AutoSkip: true, SkipRanges: []SkipRange{{Kind: "ed", Start: 1300, End: 1415}}}
	got, _ := playStandIn(t, standIn(t), opts,
		`{"event":"property-change","name":"time-pos","data":600}`,
		`{"event":"end-file","reason":"stop"}`,
		`{"event":"property-change","name":"time-pos","data":1301}`)
	if at := positions(got); !slices.Equal(at, []float64{600}) {
		t.Errorf("positions %v, want only the episode's own", at)
	}
}

func TestTheNextEpisodeKeepsMPVsWindow(t *testing.T) {
	m := standIn(t)
	playStandIn(t, m, Options{URL: "5.mkv"},
		`{"event":"property-change","name":"fullscreen","data":true}`,
		`{"event":"property-change","name":"volume","data":45}`,
		`{"event":"property-change","name":"speed","data":1.2}`,
		`{"event":"property-change","name":"mute","data":false}`,
		`{"event":"property-change","name":"window-maximized"}`,
		`{"event":"end-file","reason":"eof"}`)
	_, args := playStandIn(t, m, Options{URL: "6.mkv", Follows: true},
		`{"event":"property-change","name":"fullscreen","data":true}`)
	for _, want := range []string{"--fullscreen=yes", "--mute=no", "--speed=1.2", "--volume=45"} {
		if !slices.Contains(args, want) {
			t.Errorf("the next episode is missing %s: %q", want, args)
		}
	}
	if slices.ContainsFunc(args, func(a string) bool { return strings.HasPrefix(a, "--window-maximized") }) {
		t.Errorf("a value mpv never gave was passed on: %q", args)
	}
	if _, args = playStandIn(t, m, Options{URL: "other.mkv"}); slices.Contains(args, "--fullscreen=yes") {
		t.Errorf("an episode opened by hand took over the last window: %q", args)
	}
}

func TestPlayersComeToTheFront(t *testing.T) {
	m := standIn(t)
	raised := []int{}
	m.WithDesktop(Desktop{
		InFront: func(int) bool { return true },
		Raise:   func() func(int) { return func(pid int) { raised = append(raised, pid) } },
	})
	position := `{"event":"property-change","name":"time-pos","data":10}`
	playStandIn(t, m, Options{URL: "5.mkv"}, position)
	if len(raised) != 1 || raised[0] <= 0 {
		t.Fatalf("raised %v, want the window opened by hand", raised)
	}
	playStandIn(t, m, Options{URL: "6.mkv", Follows: true}, position)
	if len(raised) != 2 {
		t.Errorf("raised %v, want the next episode in front too: the last one was", raised)
	}
	m.desk.inside = time.Now().Add(-time.Hour)
	playStandIn(t, m, Options{URL: "7.mkv", Follows: true}, position)
	if len(raised) != 2 {
		t.Errorf("raised %v: the next episode came over what the viewer moved on to", raised)
	}
}

func TestMPVTitleAndRepeat(t *testing.T) {
	got := argsOf(t, Options{Title: "Money $ ${path}"})
	for _, want := range []string{"--title=Money $$ $${path}", "--force-media-title=Money $ ${path}", "--loop-file=no", "--loop-playlist=no"} {
		if !slices.Contains(got, want) {
			t.Errorf("%s missing from %q", want, got)
		}
	}
}

func TestSubtitleTrackArgs(t *testing.T) {
	v := NewVLC(at(""), discardLog())
	one := func(args []string, prefix string) string {
		if i := slices.IndexFunc(args, func(a string) bool { return strings.HasPrefix(a, prefix) }); i >= 0 {
			return args[i]
		}
		return ""
	}
	for _, c := range []struct {
		track    int
		mpv, vlc string
	}{{0, "", ""}, {2, "--sid=2", "--sub-track=1"}, {NoSubtitles, "--sid=no", "--sub-track=999"}} {
		if got := one(argsOf(t, Options{SubTrack: c.track}), "--sid="); got != c.mpv {
			t.Errorf("mpv, track %d: %q, want %q", c.track, got, c.mpv)
		}
		if got := one(v.args(Options{SubTrack: c.track}, control{}), "--sub-track="); got != c.vlc {
			t.Errorf("VLC, track %d: %q, want %q", c.track, got, c.vlc)
		}
	}
}

func TestChooseSubtitle(t *testing.T) {
	signs := transcode.Stream{Language: "eng", Title: "Signs & Songs", Default: true}
	full := transcode.Stream{Language: "eng", Title: "Full Subtitles"}
	forced := transcode.Stream{Language: "eng", Forced: true}
	spanish := transcode.Stream{Language: "spa"}
	english := []string{"en"}
	for _, c := range []struct {
		name  string
		subs  []transcode.Stream
		audio string
		dub   string
		want  int
	}{
		{"Japanese, signs first and default", []transcode.Stream{signs, full}, "jpn", "signs", 2},
		{"Japanese, forced track first", []transcode.Stream{spanish, forced, full}, "jpn", "signs", 3},
		{"Japanese, nothing to mix up", []transcode.Stream{spanish, full}, "jpn", "signs", 0},
		{"Japanese, only signs", []transcode.Stream{signs}, "jpn", "off", 1},
		{"a dub, signs wanted", []transcode.Stream{full, signs}, "eng", "signs", 2},
		{"a dub, no signs track", []transcode.Stream{full}, "eng", "signs", NoSubtitles},
		{"a dub, no subtitles wanted", []transcode.Stream{full, signs}, "eng", "off", NoSubtitles},
		{"a dub, same as with Japanese", []transcode.Stream{signs, full}, "eng", "same", 2},
		{"a dub in a language not read", []transcode.Stream{signs, full}, "ger", "off", 2},
		{"no language matches", []transcode.Stream{spanish}, "jpn", "signs", 0},
		{"no tracks", nil, "eng", "signs", 0},
	} {
		if got := ChooseSubtitle(c.subs, english, c.audio, c.dub); got != c.want {
			t.Errorf("%s: %d, want %d", c.name, got, c.want)
		}
	}
}

func TestWriteChaptersKeepsTheFilesOwn(t *testing.T) {
	path := filepath.Join(t.TempDir(), "c.ini")
	own := []transcode.Chapter{
		{Title: "Prologue", Start: 0, End: 90}, {Title: "Part A", Start: 90, End: 700},
		{Title: "Part B; #2", Start: 700, End: 1440},
	}
	if err := WriteChapters(path, []SkipRange{
		{Kind: "op", Start: 90.4, End: 180, Source: "marked"}, {Kind: "ed", Start: 1300, End: 1390, Source: "aniskip"},
	}, 1440, own...); err != nil {
		t.Fatal(err)
	}
	body, _ := os.ReadFile(path)
	var got []string
	for line := range strings.SplitSeq(string(body), "\n") {
		if v, ok := strings.CutPrefix(line, "START="); ok {
			got = append(got, v)
		} else if v, ok := strings.CutPrefix(line, "title="); ok {
			got = append(got, v)
		}
	}
	want := []string{"0", "Prologue", "90000", "Opening", "180000", "Part A", "700000", `Part B\; \#2`,
		"1300000", "Ending", "1390000", `Part B\; \#2`}
	if !slices.Equal(got, want) {
		t.Errorf("chapters %q, want %q", got, want)
	}
}
