package deps

import (
	"os/exec"
	"runtime"
	"slices"
	"strings"
	"testing"
)

func TestComponentFilesPerOS(t *testing.T) {
	cases := []struct {
		name, goos string
		want       []string
	}{
		{"ffmpeg", "windows", []string{"ffmpeg.exe", "ffprobe.exe"}},
		{"ffmpeg", "linux", []string{"ffmpeg", "ffprobe"}},
		{"mpv", "windows", []string{"mpv.exe", "mpv.com"}},
		{"mpv", "linux", []string{"mpv"}},
		{"mpv", "darwin", []string{"mpv"}},
		{"cloudflared", "windows", []string{"cloudflared.exe"}},
		{"cloudflared", "linux", []string{"cloudflared"}},
		{"cloudflared", "darwin", []string{"cloudflared"}},
		{"photoshop", "windows", nil},
	}
	for _, c := range cases {
		if got := componentFilesFor(c.name, c.goos); !slices.Equal(got, c.want) {
			t.Errorf("%s on %s: files %v, want %v", c.name, c.goos, got, c.want)
		}
	}
}

func TestManualCommandOnlyForUnfetchable(t *testing.T) {
	if ManualCommand("anime4k") != "" {
		t.Error("anime4k is auto-fetched everywhere; it should have no manual command")
	}
	if runtime.GOOS == "windows" {
		for _, name := range []string{"ffmpeg", "mpv"} {
			if ManualCommand(name) != "" {
				t.Errorf("%s is auto-fetched on Windows", name)
			}
		}
	}
}

func TestAMacGetsTheWholeFFmpeg(t *testing.T) {
	if got := manualCommandFor("ffmpeg", "darwin"); got != "brew install ffmpeg-full" {
		t.Errorf("ffmpeg: %q", got)
	}
	if got := manualCommandFor("mpv", "darwin"); got != "brew install mpv" {
		t.Errorf("mpv: %q", got)
	}
}

func TestLinuxIsToldItsOwnInstallCommand(t *testing.T) {
	was := lookPath
	t.Cleanup(func() { lookPath = was })
	for has, want := range map[string]string{
		"apt":    "sudo apt install mpv",
		"dnf":    "sudo dnf install mpv",
		"pacman": "sudo pacman -S mpv",
		"zypper": "sudo zypper install mpv",
		"emerge": "Install mpv with your package manager",
	} {
		lookPath = func(name string) (string, error) {
			if name == has {
				return name, nil
			}
			return "", exec.ErrNotFound
		}
		if got := manualCommandFor("mpv", "linux"); got != want {
			t.Errorf("with %s: %q, want %q", has, got, want)
		}
	}
}

func TestFfmpegLinuxURL(t *testing.T) {
	for _, arch := range []string{"amd64", "arm64"} {
		url, err := ffmpegLinuxURLFor(arch)
		if err != nil || !strings.HasSuffix(url, ".tar.xz") || !strings.Contains(url, arch) {
			t.Errorf("%s: %q, %v", arch, url, err)
		}
	}
	if _, err := ffmpegLinuxURLFor("riscv64"); err == nil {
		t.Error("an unsupported arch should not resolve a URL")
	}
}

func TestFfmpegLinuxURLCoversThirtyTwoBit(t *testing.T) {
	for arch, want := range map[string]string{"386": "i686", "arm": "armhf"} {
		url, err := ffmpegLinuxURLFor(arch)
		if err != nil || !strings.Contains(url, want) {
			t.Errorf("%s: %q, %v", arch, url, err)
		}
	}
}
