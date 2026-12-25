package transcode

import (
	"io"
	"log/slog"
	"path/filepath"
	"testing"
)

func TestAnInstalledConverterIsUsedAtOnce(t *testing.T) {
	ffmpeg, ffprobe := binaries(t)
	clip := longClip(t, ffmpeg, 6000, false)
	quiet := slog.New(slog.NewTextHandler(io.Discard, nil))
	broken := filepath.Join(t.TempDir(), "broken")

	m := NewManager(broken, broken, t.TempDir(), "libx264", quiet)
	prober, subs, thumbs := NewProber(broken), NewSubtitles(broken), NewThumbnails(t.Context(), broken, quiet)
	if m.Installed() {
		t.Fatal("a converter that is not there is called installed")
	}
	if _, err := prober.Probe(t.Context(), clip); err == nil {
		t.Fatal("a missing ffprobe read the file")
	}

	m.UseTools(ffmpeg, ffprobe)
	prober.UseTool(ffprobe)
	subs.UseTool(ffmpeg)
	thumbs.UseTool(ffmpeg)

	if !m.Installed() {
		t.Error("the new converter is not known")
	}
	if _, err := prober.Probe(t.Context(), clip); err != nil {
		t.Errorf("the new ffprobe is not used: %v", err)
	}
	s, err := m.Open(t.Context(), "1-1", clip)
	if err != nil {
		t.Fatal(err)
	}
	defer m.Close("1-1")
	if want := absolute(ffmpeg); s.ffmpeg != want || subs.ffmpeg.path() != want || thumbs.ffmpeg.path() != want {
		t.Errorf("episodes run through %q, subtitles %q, previews %q, want %q", s.ffmpeg, subs.ffmpeg.path(), thumbs.ffmpeg.path(), want)
	}
}
