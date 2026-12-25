package transcode

import (
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
)

func TestTheNearReadHasTheSameLinesAsTheWholeRead(t *testing.T) {
	ffmpeg, _ := binaries(t)
	src := t.TempDir()
	var srt strings.Builder
	for i := range 100 {
		at := i * 4
		fmt.Fprintf(&srt, "%d\n00:%02d:%02d,130 --> 00:%02d:%02d,770\nline %d.\n\n", i+1, at/60, at%60, at/60, at%60+2, at)
	}
	subs := filepath.Join(src, "subs.srt")
	if err := os.WriteFile(subs, []byte(srt.String()), 0o644); err != nil {
		t.Fatal(err)
	}
	for codec, as := range map[string]string{"subrip": "subrip", "ass": "ass"} {
		clip := filepath.Join(src, codec+".mkv")
		if out, err := exec.Command(ffmpeg, "-hide_banner", "-loglevel", "error", "-y",
			"-f", "lavfi", "-i", "color=size=64x64:rate=10:duration=400", "-i", subs, "-map", "0:v", "-map", "1:s",
			"-c:v", "libx264", "-preset", "ultrafast", "-g", "20", "-c:s", as, "-output_ts_offset", "2", clip).CombinedOutput(); err != nil {
			t.Fatalf("mux: %v: %s", err, out)
		}
		s, dir := NewSubtitles(ffmpeg), t.TempDir()
		if err := s.ReadNear(t.Context(), clip, dir, 1, codec, 101.377); err != nil {
			t.Fatal(err)
		}
		path := s.Path(dir, 1, codec)
		near, _ := os.ReadFile(path)
		if s.Whole(path) || !strings.Contains(string(near), "line 100.") || strings.Contains(string(near), "line 40.") || strings.Contains(string(near), "line 240.") {
			t.Errorf("%s: whole %v, near the playhead:\n%s", codec, s.Whole(path), near)
		}

		plain, err := s.Extract(t.Context(), clip, t.TempDir(), 1, codec, true)
		if err != nil {
			t.Fatal(err)
		}
		want, _ := os.ReadFile(plain)
		if !holdsAll(string(want), string(near)) {
			t.Errorf("%s: the near read has lines the whole read does not:\n%s", codec, near)
		}
		if err := s.ReadWhole(t.Context(), clip, dir, 1, codec); err != nil {
			t.Fatal(err)
		}
		if got, _ := os.ReadFile(path); !s.Whole(path) || string(got) != string(want) {
			t.Errorf("%s: whole %v, the finished track differs from the file's own", codec, s.Whole(path))
		}
	}
}

func TestAStretchWithoutLinesStillGivesTheStyles(t *testing.T) {
	ffmpeg, _ := binaries(t)
	clip := testMKV(t, ffmpeg, 200)
	s, dir := NewSubtitles(ffmpeg), t.TempDir()
	if err := s.ReadNear(t.Context(), clip, dir, 2, "ass", 60); err != nil {
		t.Fatal(err)
	}
	if text, _ := os.ReadFile(s.Path(dir, 2, "ass")); !strings.Contains(string(text), "Style: ") || s.Cues(dir, 2, "ass") != 0 {
		t.Errorf("got:\n%s", text)
	}
}
