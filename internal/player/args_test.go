package player

import (
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"yoru/internal/sound"
)

func argsOf(t *testing.T, opts Options) []string {
	t.Helper()
	m := New(at(filepath.Join(t.TempDir(), "mpv.exe")), "sock", nil)
	m.options, m.profiles = " --sub-border-style x\n --sub-outline-color x\n", "default high-quality fast"
	opts.URL = "episode.mkv"
	got := m.args(opts)
	if got[0] != "--input-ipc-server=sock" || got[len(got)-1] != "episode.mkv" {
		t.Fatalf("%q", got)
	}
	return got
}

func TestMPVsDecodingFollowsTheChoices(t *testing.T) {
	for name, c := range map[string]struct {
		opts Options
		want string
	}{
		"as it comes":        {Options{}, "--hwdec=auto-safe"},
		"softened":           {Options{Soften: true}, "--hwdec=auto-copy-safe"},
		"software":           {Options{SoftwareDecode: true}, ""},
		"software, softened": {Options{SoftwareDecode: true, Soften: true}, ""},
	} {
		got := argsOf(t, c.opts)
		i := slices.IndexFunc(got, func(a string) bool { return strings.HasPrefix(a, "--hwdec") })
		if c.want == "" && i >= 0 || c.want != "" && (i < 0 || got[i] != c.want) {
			t.Errorf("%s: %q", name, got)
		}
		if softened := slices.Contains(got, "--vf=lavfi=[format=rgb24,photosensitivity]"); softened != c.opts.Soften {
			t.Errorf("%s: flashes softened %v", name, softened)
		}
	}
}

func TestMPVIsToldWhereAndHowToPlay(t *testing.T) {
	plain := argsOf(t, Options{})
	for _, unwanted := range []string{"--start", "--chapters-file", "--alang", "--slang", "--deband", "--glsl", "--vo", "--profile", "--af"} {
		if slices.ContainsFunc(plain, func(a string) bool { return strings.HasPrefix(a, unwanted) }) {
			t.Errorf("%s with nothing chosen: %q", unwanted, plain)
		}
	}
	if !slices.Contains(plain, "--title=Yoru") {
		t.Errorf("no title: %q", plain)
	}
	got := argsOf(t, Options{Title: "Show 5", StartAt: 61.5, ChaptersFile: "c.ini", Audio: "dub", SubLanguages: []string{"en"},
		Deband: true, Sound: sound.Options{Mono: true}, Extra: []string{"--mute=yes"}})
	for _, want := range []string{"--title=Show 5", "--start=61.500", "--chapters-file=c.ini", "--alang=eng,en,english", "--deband=yes", "--mute=yes"} {
		if !slices.Contains(got, want) {
			t.Errorf("%s missing from %q", want, got)
		}
	}
	for _, prefix := range []string{"--slang=", "--af=lavfi="} {
		if !slices.ContainsFunc(got, func(a string) bool { return strings.HasPrefix(a, prefix) }) {
			t.Errorf("%s missing from %q", prefix, got)
		}
	}
	if i, j := slices.Index(got, "--mute=yes"), slices.Index(got, "episode.mkv"); i > j {
		t.Error("options after the file")
	}
}

func TestAnime4KNeedsAllItsShaders(t *testing.T) {
	dir := t.TempDir()
	m := New(at(filepath.Join(dir, "mpv.exe")), "sock", discardLog()).WithShaders(dir)
	m.options, m.profiles = " ", "gpu-hq"
	opts := Options{URL: "x", Anime4K: true, Anime4KMode: "A", Anime4KSize: "M"}
	if got := m.args(opts); slices.ContainsFunc(got, func(a string) bool { return strings.HasPrefix(a, "--glsl") || strings.HasPrefix(a, "--vo=") }) {
		t.Fatalf("with no shaders: %q", got)
	}
	for _, name := range Anime4KChain(opts.Anime4KMode, opts.Anime4KSize) {
		os.WriteFile(filepath.Join(dir, name), []byte("x"), 0o644)
	}
	got := m.args(opts)
	if !slices.Contains(got, "--vo=gpu-next") || !slices.Contains(got, "--profile=gpu-hq") {
		t.Errorf("%q, want the older profile name where the newer is unknown", got)
	}
	if n := strings.Count(strings.Join(got, " "), "--glsl-shaders-append="); n != len(Anime4KChain(opts.Anime4KMode, opts.Anime4KSize)) {
		t.Errorf("%d shaders passed", n)
	}
}

func TestWhichRangesAreSkipped(t *testing.T) {
	ranges := []SkipRange{{Kind: "op", Source: "marked"}, {Kind: "mixed-ed", Source: "found"}, {Kind: "recap", Source: "marked"},
		{Kind: "preview", Source: "aniskip"}, {Kind: "eyecatch", Source: "aniskip"}, {Kind: "skip", Source: "chapters"}, {Kind: "other", Source: "chapters"}}
	kinds := func(rs []SkipRange) (out []string) {
		for _, r := range rs {
			out = append(out, r.Kind)
		}
		return out
	}
	for _, c := range []struct {
		skip AutoSkip
		want []string
	}{
		{AutoSkip{}, []string{"skip"}},
		{AutoSkip{Opening: true}, []string{"op", "skip"}},
		{AutoSkip{Ending: true, Recap: true}, []string{"mixed-ed", "recap", "skip"}},
		{AutoSkip{Preview: true}, []string{"preview", "eyecatch", "skip"}},
	} {
		if got := kinds(c.skip.Skipped(ranges)); !slices.Equal(got, c.want) {
			t.Errorf("%+v skips %v, want %v", c.skip, got, c.want)
		}
	}
	if got := kinds(From(ranges, "marked")); !slices.Equal(got, []string{"op", "recap"}) {
		t.Errorf("from marks: %v", got)
	}
	if got := From(ranges, "nowhere"); got != nil {
		t.Errorf("from nowhere: %v", got)
	}
}
