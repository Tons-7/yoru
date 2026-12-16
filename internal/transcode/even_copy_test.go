package transcode

import (
	"context"
	"log/slog"
	"math"
	"net/http"
	"net/http/httptest"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func tenSecondKeyframes(t *testing.T, ffmpeg, clip string) {
	t.Helper()
	if o, err := exec.Command(ffmpeg, "-hide_banner", "-loglevel", "error", "-y",
		"-f", "lavfi", "-i", "testsrc2=size=320x180:rate=24000/1001:duration=180",
		"-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=180",
		"-c:v", "libx264", "-preset", "fast", "-bf", "2", "-pix_fmt", "yuv420p",
		"-g", "100000", "-sc_threshold", "0", "-force_key_frames", "expr:gte(t,n_forced*10)",
		"-c:a", "aac", "-ac", "2", clip).CombinedOutput(); err != nil {
		t.Fatalf("build clip: %v\n%s", err, o)
	}
}

func TestAPictureWithNoKeyframeIndexStaysOnItsSlots(t *testing.T) {
	ffmpeg, ffprobe := binaries(t)
	clip := filepath.Join(t.TempDir(), "clip.mp4")
	tenSecondKeyframes(t, ffmpeg, clip)

	m := NewManager(ffmpeg, ffprobe, t.TempDir(), "libx264", slog.New(slog.NewTextHandler(testWriter{t}, nil)))
	ctx, cancel := context.WithTimeout(context.Background(), 4*time.Minute)
	defer cancel()
	s, err := m.Open(ctx, "uncut", clip)
	if err != nil {
		t.Fatal(err)
	}
	defer m.Close("uncut")
	plan := s.CurrentPlan()
	if plan.VideoCopy || !strings.Contains(plan.Reason, "no keyframe index") {
		t.Fatalf("a picture copied without a keyframe index cannot keep to even slots: plan %+v", plan)
	}
	if _, err := s.WaitInit(ctx, 0, time.Minute); err != nil {
		t.Fatal(err)
	}
	check := func(n int, how string) {
		t.Helper()
		if err := s.WaitSegment(ctx, n, 90*time.Second); err != nil {
			t.Fatalf("%s: segment %d: %v", how, n, err)
		}
		from, to := s.segmentStart(n), s.segmentStart(n+1)
		vf, vl, key, ok := spanOf(t, ffprobe, s, n, "v:0")
		if !ok || !key || math.Abs(vf-from) > 0.05 || vl > to+0.05 {
			t.Errorf("%s: segment %d's picture runs %.3f-%.3f (keyframe first %v), the playlist puts it at %.3f-%.3f", how, n, vf, vl, key, from, to)
		}
	}
	for n := range 5 {
		check(n, "in order")
	}
	for _, n := range []int{20, 21, 22} {
		forgetSegment(s, n)
	}
	for _, n := range []int{20, 21, 22} {
		check(n, "after a jump")
	}
	for _, n := range []int{11, 12, 13} {
		forgetSegment(s, n)
	}
	for _, n := range []int{11, 12, 13} {
		check(n, "after a second jump")
	}
	s.SetAudioTrack(0)
	if s.CurrentPlan().VideoCopy {
		t.Error("planning again, after a sound or track change, went back to copying the picture")
	}
}

func TestADownloadMissingItsEndIsIndexedThroughTheStream(t *testing.T) {
	ffmpeg, ffprobe := binaries(t)
	dir := t.TempDir()
	clip := filepath.Join(dir, "clip.mkv")
	tenSecondKeyframes(t, ffmpeg, clip)
	whole, err := os.ReadFile(clip)
	if err != nil {
		t.Fatal(err)
	}
	partial := append([]byte(nil), whole...)
	clear(partial[len(partial)*6/10:])
	onDisk := filepath.Join(dir, "partial.mkv")
	if err := os.WriteFile(onDisk, partial, 0o644); err != nil {
		t.Fatal(err)
	}
	engine := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		http.ServeFile(w, r, clip)
	}))
	defer engine.Close()

	m := NewManager(ffmpeg, ffprobe, t.TempDir(), "libx264", slog.New(slog.NewTextHandler(testWriter{t}, nil)))
	ctx, cancel := context.WithTimeout(context.Background(), 4*time.Minute)
	defer cancel()
	if keys, err := keyframesOf(ctx, onDisk); err == nil && coversEpisode(keys, 180) == nil {
		t.Fatal("the copy on disk still has its keyframe index; the test proves nothing")
	}
	s, err := m.OpenProbing(ctx, "arriving", engine.URL+"/clip.mkv", onDisk)
	if err != nil {
		t.Fatal(err)
	}
	defer m.Close("arriving")
	if plan := s.CurrentPlan(); !s.sliced() || !plan.VideoCopy {
		t.Fatalf("the keyframe index should come through the stream: sliced %v, plan %+v", s.sliced(), plan)
	}
	if _, err := s.WaitInit(ctx, 0, time.Minute); err != nil {
		t.Fatal(err)
	}
	for _, n := range []int{0, 1, 2} {
		if err := s.WaitSegment(ctx, n, 90*time.Second); err != nil {
			t.Fatalf("segment %d: %v", n, err)
		}
		if vf, _, key, ok := spanOf(t, ffprobe, s, n, "v:0"); !ok || !key || math.Abs(vf-s.segmentStart(n)) > 0.002 {
			t.Errorf("segment %d's picture starts at %.3f (keyframe %v), planned %.3f", n, vf, key, s.segmentStart(n))
		}
	}
}
