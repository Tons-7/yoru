package player

import (
	"context"
	"io"
	"log/slog"
	"os"
	"path/filepath"
	"runtime"
	"slices"
	"strings"
	"testing"
)

func TestVLCArgs(t *testing.T) {
	v := NewVLC(at(""), slog.New(slog.NewTextHandler(io.Discard, nil)))
	ctl := control{port: 8089, password: "pw"}
	was := hostOS
	t.Cleanup(func() { hostOS = was })
	hostOS = "windows"
	args := v.args(Options{URL: "http://127.0.0.1:3030/s", Title: "Ep 3", StartAt: 61.5, Audio: "dub", SubLanguages: []string{"en"}}, ctl)
	if !slices.ContainsFunc(args, func(a string) bool { return strings.HasPrefix(a, "--sub-language=") && strings.Contains(a, "en") }) {
		t.Errorf("no subtitle language in %v", args)
	}

	if last := args[len(args)-1]; last != "http://127.0.0.1:3030/s" {
		t.Errorf("the stream must come last, got %q", last)
	}
	for _, want := range []string{
		"--no-one-instance", "--extraintf=http", "--http-host=127.0.0.1", "--http-port=8089", "--http-password=pw",
		"--meta-title=Ep 3", "--start-time=61.500", "--audio-language=eng,en,english",
	} {
		if !slices.Contains(args, want) {
			t.Errorf("missing %q in %v", want, args)
		}
	}
	for _, want := range []string{"--no-loop", "--no-repeat", "--no-play-and-exit"} {
		if !slices.Contains(args, want) {
			t.Errorf("a choice VLC remembered can stop Auto next: %q missing in %v", want, args)
		}
	}
	hostOS = "darwin"
	if slices.Contains(v.args(Options{URL: "x"}, ctl), "--no-one-instance") {
		t.Error("VLC on a Mac quits at once when given --no-one-instance")
	}
	hostOS = "windows"
	if slices.Contains(args, "--play-and-exit") {
		t.Error("the end is read from the interface; VLC must not quit on its own")
	}
	for _, a := range v.args(Options{URL: "x"}, ctl) {
		if strings.HasPrefix(a, "--start") || strings.HasPrefix(a, "--audio") {
			t.Errorf("no start, no audio: %v", a)
		}
	}
}

func TestVLCRefusesToStartWhenMissing(t *testing.T) {
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	gone := filepath.Join(t.TempDir(), "gone")
	v := NewVLC(at(""), log)
	for name, p := range map[string]interface {
		Play(context.Context, Options) error
	}{"VLC": v, "VLC moved": NewVLC(at(gone), log), "mpv": New(at(gone), "", log)} {
		err := p.Play(context.Background(), Options{URL: "x"})
		if err == nil || !strings.Contains(err.Error(), "isn't installed. Install it in Settings") || strings.Contains(err.Error(), gone) {
			t.Errorf("%s: err = %v", name, err)
		}
	}
	if v.Running() {
		t.Error("nothing should be running")
	}
}

func TestResolveVLCTakesAFolderOrABinary(t *testing.T) {
	if runtime.GOOS != "windows" {
		t.Skip("the install layout differs per OS")
	}
	dir := t.TempDir()
	install := filepath.Join(dir, "VideoLAN", "VLC")
	if err := os.MkdirAll(install, 0o755); err != nil {
		t.Fatal(err)
	}
	binary := filepath.Join(install, "vlc.exe")
	if err := os.WriteFile(binary, []byte("MZ"), 0o755); err != nil {
		t.Fatal(err)
	}

	if got := ResolveVLC(install); got != binary {
		t.Errorf("folder: got %q, want %q", got, binary)
	}
	if got := ResolveVLC(binary); got != binary {
		t.Errorf("binary: got %q", got)
	}
	if got := ResolveVLC(filepath.Join(dir, "nope")); got != "" {
		t.Errorf("a path that is not there must report nothing, got %q", got)
	}
}

func TestSkipTargetDoesNotLoopOnItsOwnBoundary(t *testing.T) {
	ranges := []SkipRange{{Kind: "op", Start: 10, End: 100}, {Kind: "ed", Start: 1300, End: 1390}}
	if r, ok := skipTarget(ranges, 50, -1); !ok || r.Kind != "op" {
		t.Errorf("inside the opening: %v %v", r, ok)
	}
	if _, ok := skipTarget(ranges, 100, 100); ok {
		t.Error("landing on the end of the range just skipped must not skip again")
	}
	if _, ok := skipTarget(ranges, 50, 100); ok {
		t.Error("going back into the range just skipped must not skip it again")
	}
	if r, ok := skipTarget(ranges, 1350, 100); !ok || r.Kind != "ed" {
		t.Errorf("inside the ending after the opening was skipped: %v %v", r, ok)
	}
	if _, ok := skipTarget(ranges, 500, 100); ok {
		t.Error("outside every range")
	}
}
