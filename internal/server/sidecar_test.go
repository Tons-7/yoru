package server

import (
	"os"
	"path/filepath"
	"testing"
)

func TestSidecarsAreTheFilesNamedAfterTheVideo(t *testing.T) {
	dir := t.TempDir()
	for _, name := range []string{
		"Show - 01.mkv", "Show - 01.en.ass", "show - 01.ENG.forced.srt", "Show - 01.srt",
		"Show - 010.ass", "Other.ass", "Show - 01.nfo",
		"Show - 01.en-US.srt", "Show - 01.pt_BR.ass", "Show - 01.my-notes.srt",
	} {
		if err := os.WriteFile(filepath.Join(dir, name), []byte("x"), 0o644); err != nil {
			t.Fatal(err)
		}
	}

	got := sidecars(filepath.Join(dir, "Show - 01.mkv"))
	want := []sidecar{
		{language: "en", title: "en-us", codec: "subrip"},
		{language: "en", codec: "ass"},
		{title: "my-notes", codec: "subrip"},
		{language: "pt", title: "pt_br", codec: "ass"},
		{codec: "subrip"},
		{language: "eng", title: "eng.forced", codec: "subrip"},
	}
	if len(got) != len(want) {
		t.Fatalf("sidecars = %+v, want %d", got, len(want))
	}
	for i, w := range want {
		g := got[i]
		if g.language != w.language || g.title != w.title || g.codec != w.codec {
			t.Errorf("sidecar %d = %+v, want %+v", i, g, w)
		}
	}

	if got := sidecars("http://127.0.0.1:1/torrents/1/stream/0"); got != nil {
		t.Errorf("a torrent's stream has sidecars %+v", got)
	}
}
