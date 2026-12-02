package server

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"yoru/internal/config"
)

func TestSetupExplainsHalfATranscoder(t *testing.T) {
	t.Setenv("PATH", "")
	bin := t.TempDir()
	h := newHarness(t, config.Config{BinDir: bin}, nil)
	problem := func() string {
		return halfTranscoder(h.server.hasBinary("ffmpeg"), h.server.hasBinary("ffprobe"))
	}

	if got := problem(); got != "" {
		t.Fatalf("neither installed is plainly not installed, got %q", got)
	}

	os.WriteFile(filepath.Join(bin, config.ExeName("ffmpeg")), []byte("x"), 0o755)
	if got := problem(); !strings.Contains(got, "ffprobe is not") {
		t.Fatalf("ffmpeg alone: %q", got)
	}

	os.WriteFile(filepath.Join(bin, config.ExeName("ffprobe")), []byte("x"), 0o755)
	if got := problem(); got != "" {
		t.Fatalf("both installed needs no explanation, got %q", got)
	}
}
