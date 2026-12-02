package deps

import (
	"io"
	"log/slog"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func TestLiveInstallUnpacksRealSevenZips(t *testing.T) {
	if os.Getenv("YORU_LIVE") == "" {
		t.Skip("set YORU_LIVE=1 to download mpv and ffmpeg")
	}
	bin := t.TempDir()
	m := New(bin, slog.New(slog.NewTextHandler(io.Discard, nil)))

	var names []string
	for _, c := range components {
		if ManualCommand(c.name) == "" {
			names = append(names, c.name)
		}
	}
	if only := os.Getenv("YORU_LIVE_DEPS"); only != "" {
		names = strings.Split(only, ",")
	}
	for _, name := range names {
		if err := m.Install(name); err != nil {
			t.Fatal(err)
		}
	}

	deadline := time.Now().Add(55 * time.Minute)
	for time.Now().Before(deadline) {
		done := 0
		for _, p := range m.Status() {
			switch p.Stage {
			case StageFailed:
				t.Fatalf("%s: %s", p.Component, p.Error)
			case StageDone:
				done++
			}
		}
		if done == len(names) {
			break
		}
		time.Sleep(2 * time.Second)
	}

	for _, name := range names {
		for _, want := range componentFiles(name) {
			if _, err := os.Stat(filepath.Join(bin, want)); err != nil {
				t.Errorf("%s not installed: %v", want, err)
			}
		}
	}
	for _, p := range m.Status() {
		if p.Unchecked {
			t.Errorf("%s was installed without a checksum", p.Component)
		}
	}
}

func TestLivePinnedDigests(t *testing.T) {
	if os.Getenv("YORU_LIVE") == "" {
		t.Skip("set YORU_LIVE=1 to ask GitHub")
	}
	m := New(t.TempDir(), slog.New(slog.NewTextHandler(io.Discard, nil)))
	digests := func(repo, tag string) map[string]string {
		var rel ghRelease
		if err := m.getJSON(t.Context(), m.github+"/repos/"+repo+"/releases/tags/"+tag, &rel); err != nil {
			t.Fatal(err)
		}
		out := map[string]string{}
		for _, a := range rel.Assets {
			out[a.Name] = sha256Of(a.Digest)
		}
		return out
	}
	got := digests("cloudflare/cloudflared", CloudflaredVersion)
	for system, a := range cloudflaredAssets {
		if got[a.name] != a.digest {
			t.Errorf("cloudflared for %s: GitHub serves %q, pinned %q", system, got[a.name], a.digest)
		}
	}
	for tag, want := range anime4kSums {
		sums := digests("bloc97/Anime4K", tag)
		found := false
		for _, sum := range sums {
			found = found || sum == want || sum == ""
		}
		if !found {
			t.Errorf("Anime4K %s: GitHub serves %v, pinned %s", tag, sums, want)
		}
	}
}
