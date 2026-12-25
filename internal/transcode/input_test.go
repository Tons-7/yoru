package transcode

import (
	"bytes"
	"encoding/binary"
	"errors"
	"fmt"
	"io/fs"
	"log/slog"
	"math"
	"net/http"
	"net/http/httptest"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"strings"
	"sync/atomic"
	"testing"
	"time"
)

func dashPlaylist(target string) []byte {
	return []byte(`<?xml version="1.0"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" profiles="urn:mpeg:dash:profile:isoff-on-demand:2011" type="static" mediaPresentationDuration="PT6S" minBufferTime="PT2S">
<Period><AdaptationSet mimeType="video/mp4"><Representation id="1" bandwidth="100000" codecs="avc1.42c01e" width="320" height="240"><BaseURL>` + target + `</BaseURL></Representation></AdaptationSet></Period></MPD>
`)
}

func baitedFile(t *testing.T, ffmpeg string) (served, onDisk, bait string, hits *atomic.Int32) {
	t.Helper()
	dir := t.TempDir()
	bait = filepath.Join(dir, "bait.mp4")
	if out, err := exec.Command(ffmpeg, "-hide_banner", "-loglevel", "error", "-y",
		"-f", "lavfi", "-i", "testsrc2=size=320x240:rate=24:duration=6", "-f", "lavfi", "-i", "sine=duration=6",
		"-c:v", "libx264", "-preset", "ultrafast", "-c:a", "aac",
		"-movflags", "+dash+frag_keyframe+empty_moov+default_base_moof", bait).CombinedOutput(); err != nil {
		t.Fatalf("%v: %s", err, out)
	}
	hits = &atomic.Int32{}
	other := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		hits.Add(1)
		http.ServeFile(w, r, bait)
	}))
	t.Cleanup(other.Close)
	remoteFake := filepath.Join(dir, "remote.mkv")
	onDisk = filepath.Join(dir, "disk.mkv")
	os.WriteFile(remoteFake, dashPlaylist(other.URL+"/bait.mp4"), 0o644)
	os.WriteFile(onDisk, dashPlaylist("bait.mp4"), 0o644)
	engine := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		http.ServeFile(w, r, remoteFake)
	}))
	t.Cleanup(engine.Close)
	return engine.URL + "/torrents/1/stream/0", onDisk, bait, hits
}

func TestAFakeVideoOpensNothingElse(t *testing.T) {
	ffmpeg, ffprobe := binaries(t)
	served, onDisk, _, hits := baitedFile(t, ffmpeg)
	quiet := slog.New(slog.DiscardHandler)

	if err := exec.Command(ffprobe, "-v", "error", served).Run(); err != nil || hits.Load() == 0 {
		t.Skipf("this ffprobe doesn't follow the playlist by itself: %v", err)
	}
	if err := exec.Command(ffprobe, "-v", "error", onDisk).Run(); err != nil {
		t.Fatalf("this ffprobe doesn't open the file beside the playlist by itself: %v", err)
	}
	hits.Store(0)

	for name, source := range map[string]string{"through the engine": served, "from disk": onDisk} {
		if info, err := NewProber(ffprobe).Probe(t.Context(), source); !errors.Is(err, ErrNotVideo) {
			t.Errorf("%s: probed %+v, %v; want it refused", name, info, err)
		}

		subs, dir := NewSubtitles(ffmpeg), t.TempDir()
		if _, err := subs.Extract(t.Context(), source, dir, 0, "ass", true); err == nil {
			t.Errorf("%s: a subtitle came out of Extract", name)
		}
		if _, err := subs.ExtractAround(t.Context(), source, dir, 0, "ass", 1); err == nil {
			t.Errorf("%s: a subtitle came out of ExtractAround", name)
		}
		for what, err := range map[string]error{
			"ReadNear":  subs.ReadNear(t.Context(), source, dir, 0, "ass", 1),
			"ReadWhole": subs.ReadWhole(t.Context(), source, dir, 0, "ass"),
		} {
			if err == nil || !strings.Contains(err.Error(), "whitelist") {
				t.Errorf("%s: %s answered %v, want the format refused", name, what, err)
			}
		}
		subs.ExtractFonts(t.Context(), source, dir, []Attachment{{Index: 0, Filename: "a.ttf"}}, true)

		thumbs := NewThumbnails(t.Context(), ffmpeg, quiet)
		sheets := t.TempDir()
		if err := os.MkdirAll(filepath.Join(sheets, "tiles"), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := thumbs.seekBatchTiles(t.Context(), source, sheets, PlanSheet(6), 90, []int{0}); err == nil {
			t.Errorf("%s: a scrub preview came out", name)
		}
		if out, err := exec.Command(ffmpeg, sheetArgs(source, "scale=160:90", filepath.Join(sheets, "all.jpg"))...).CombinedOutput(); err == nil || !strings.Contains(string(out), "whitelist") {
			t.Errorf("%s: the preview sheet answered %v: %s", name, err, out)
		}

		info := &MediaInfo{Duration: 6, Video: &Stream{Codec: "h264", BitDepth: 8}, Audio: []Stream{{Codec: "aac"}},
			Subtitles: []Stream{{Index: 1, Codec: "ass"}}}
		s := &Session{ID: "1-1", Source: source, Info: info, Plan: PlanFor(info, "libx264"), Segments: 1,
			dir: t.TempDir(), encoder: "libx264", ffmpeg: ffmpeg, log: quiet, liveSubs: true}
		for what, args := range map[string][]string{"the converter": s.args(&run{}), "live subtitles": s.subtitleArgs(0, 0)} {
			cmd := exec.Command(ffmpeg, args...)
			cmd.Dir = s.dir
			if out, err := cmd.CombinedOutput(); err == nil || !strings.Contains(string(out), "whitelist") {
				t.Errorf("%s: %s answered %v: %s", name, what, err, out)
			}
		}
	}
	if n := hits.Load(); n != 0 {
		t.Errorf("the address in the playlist was asked %d times, want never", n)
	}
}

func TestAPlaylistInTextIsNoVideo(t *testing.T) {
	_, ffprobe := binaries(t)
	for name, text := range map[string]string{
		"m3u": "#EXTM3U\n#EXTINF:6,\nbait.mp4\n", "edl": "# mpv EDL v0\nbait.mp4\n", "cue": "FILE \"bait.mp4\" WAVE\n",
		"marked utf-8": "\xEF\xBB\xBF#EXTM3U\nbait.mp4\n",
	} {
		path := filepath.Join(t.TempDir(), "fake.mkv")
		os.WriteFile(path, []byte(text+strings.Repeat("#\n", 4096)), 0o644)
		if _, err := NewProber(ffprobe).Probe(t.Context(), path); !errors.Is(err, ErrNotVideo) {
			t.Errorf("%s: %v, want it called no video", name, err)
		}
	}
	for name, head := range map[string]string{
		"avi": "RIFFabcdAVI LIST", "mkv": "\x1A\x45\xDF\xA3\x01\x00\x00\x00", "ts": "G@\x11\x10\x00B\xF0%", "mp4": "\x00\x00\x00 ftypisom",
		"not arrived": strings.Repeat("\x00", 16), "nothing": "",
	} {
		if textHead([]byte(head)) {
			t.Errorf("the start of %s was taken for text", name)
		}
	}
}

func TestRealVideosStillOpen(t *testing.T) {
	ffmpeg, ffprobe := binaries(t)
	dir := t.TempDir()
	web := httptest.NewServer(http.FileServer(http.Dir(dir)))
	t.Cleanup(web.Close)
	for ext, codecs := range map[string][]string{
		"mkv": {"libx264", "aac"}, "mp4": {"libx264", "aac"}, "m4v": {"libx264", "aac"}, "mov": {"libx264", "aac"},
		"ts": {"libx264", "aac"}, "m2ts": {"libx264", "aac"}, "avi": {"mpeg4", "mp3"}, "wmv": {"wmv2", "wmav2"},
		"flv": {"flv", "mp3"}, "webm": {"libvpx", "libopus"}, "ogm": {"libtheora", "libvorbis"}, "mpg": {"mpeg2video", "mp2"},
	} {
		args := []string{"-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "testsrc2=size=160x120:rate=25:duration=3",
			"-f", "lavfi", "-i", "sine=sample_rate=48000:duration=3", "-c:v", codecs[0], "-c:a", codecs[1]}
		if ext == "flv" {
			args = append(args, "-ar", "44100")
		}
		if ext == "ogm" {
			args = append(args, "-f", "ogg")
		}
		name := "clip #1 100% é." + ext
		path := filepath.Join(dir, name)
		if out, err := exec.Command(ffmpeg, append(args, path)...).CombinedOutput(); err != nil {
			t.Logf("%s: this ffmpeg can't make one: %s", ext, out)
			continue
		}
		plain := "clip." + ext
		os.Link(path, filepath.Join(dir, plain))
		for _, source := range []string{path, web.URL + "/" + plain} {
			info, err := NewProber(ffprobe).Probe(t.Context(), source)
			if err != nil || info.Video == nil || len(info.Audio) != 1 {
				t.Errorf("%s: %+v, %v", source, info, err)
			}
			if out, err := exec.Command(ffmpeg, append(append([]string{"-loglevel", "error"}, Input(source)...), "-f", "null", "-")...).CombinedOutput(); err != nil {
				t.Errorf("%s: %v: %s", source, err, out)
			}
		}
	}
}

func TestEveryFileIsOpenedThroughInput(t *testing.T) {
	opens := regexp.MustCompile(`"-i",? *(\S*)`)
	err := filepath.WalkDir(filepath.Join("..", ".."), func(path string, d fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if d.IsDir() && (d.Name() == "web" || strings.HasPrefix(d.Name(), ".") && len(d.Name()) > 2) {
			return filepath.SkipDir
		}
		if d.IsDir() || !strings.HasSuffix(path, ".go") || strings.HasSuffix(path, "_test.go") || d.Name() == "input.go" {
			return nil
		}
		src, err := os.ReadFile(path)
		if err != nil {
			return err
		}
		for _, m := range opens.FindAllSubmatch(src, -1) {
			if !bytes.HasPrefix(m[1], []byte(`"testsrc2=`)) && !bytes.HasPrefix(m[1], []byte(`"-w"`)) {
				t.Errorf("%s hands a file to ffmpeg by itself (%s); use Input", path, m[0])
			}
		}
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
}

func longClip(t *testing.T, ffmpeg string, milliseconds float64, tags bool) string {
	t.Helper()
	clip := filepath.Join(t.TempDir(), "clip.mkv")
	if out, err := exec.Command(ffmpeg, "-hide_banner", "-loglevel", "error", "-y",
		"-f", "lavfi", "-i", "testsrc2=size=160x120:rate=24:duration=8", "-c:v", "libx264", "-preset", "ultrafast", clip).CombinedOutput(); err != nil {
		t.Fatalf("%v: %s", err, out)
	}
	raw, err := os.ReadFile(clip)
	if err != nil {
		t.Fatal(err)
	}
	at := bytes.Index(raw, []byte{0x44, 0x89, 0x88})
	if at < 0 {
		t.Fatal("no length in the file")
	}
	binary.BigEndian.PutUint64(raw[at+3:], math.Float64bits(milliseconds))
	if !tags {
		raw = bytes.ReplaceAll(raw, []byte("DURATION"), []byte("XURATION"))
	}
	if err := os.WriteFile(clip, raw, 0o644); err != nil {
		t.Fatal(err)
	}
	return clip
}

func TestAnImpossibleLengthIsNotBelieved(t *testing.T) {
	ffmpeg, ffprobe := binaries(t)
	const claimed = 9e12

	info, err := NewProber(ffprobe).Probe(t.Context(), longClip(t, ffmpeg, claimed, true))
	if err != nil || info.Duration < 7 || info.Duration > 9 {
		t.Errorf("a wrong length beside a right one: %+v, %v; want about 8 s", info, err)
	}
	clip := longClip(t, ffmpeg, claimed, false)
	if info, err := NewProber(ffprobe).Probe(t.Context(), clip); !errors.Is(err, ErrUnreadable) {
		t.Errorf("only a wrong length: %+v, %v; want it refused", info, err)
	}
	m := NewManager(ffmpeg, ffprobe, t.TempDir(), "libx264", slog.New(slog.DiscardHandler))
	if s, err := m.Open(t.Context(), "1-1", clip); err == nil {
		t.Errorf("a stream of %d segments was opened", s.Segments)
	}

	for _, hours := range []float64{99, 1e4, 1e9} {
		if n := segmentCount(hours * 3600); n > 60001 {
			t.Errorf("%.0f hours make %d segments", hours, n)
		}
	}
	if n := segmentCount(12 * 3600); n != 7200 {
		t.Errorf("12 hours make %d segments, want 7200", n)
	}
	if info, err := NewProber(ffprobe).Probe(t.Context(), longClip(t, ffmpeg, 30*3600*1000, false)); err != nil || info.Duration != 30*3600 {
		t.Errorf("30 hours: %+v, %v; want them believed", info, err)
	}
}

func TestTwoTracksThatLookAlikeAreBothKept(t *testing.T) {
	ffmpeg, ffprobe := binaries(t)
	make := func(pictures int) *MediaInfo {
		clip := filepath.Join(t.TempDir(), fmt.Sprintf("clip%d.avi", pictures))
		args := []string{"-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "testsrc2=size=160x120:rate=25:duration=2",
			"-f", "lavfi", "-i", "sine=frequency=440:duration=2", "-f", "lavfi", "-i", "sine=frequency=880:duration=2"}
		for range pictures {
			args = append(args, "-map", "0:v")
		}
		args = append(args, "-map", "1:a", "-map", "2:a", "-c:v", "mpeg4", "-c:a", "mp3", clip)
		if out, err := exec.Command(ffmpeg, args...).CombinedOutput(); err != nil {
			t.Fatalf("%v: %s", err, out)
		}
		info, err := NewProber(ffprobe).Probe(t.Context(), clip)
		if err != nil {
			t.Fatal(err)
		}
		return info
	}
	if got := make(1).Audio; len(got) != 2 {
		t.Errorf("an unlabelled dual audio file has %d audio tracks, want 2", len(got))
	}
	if got := make(2).Audio; len(got) != 1 {
		t.Errorf("a file read twice over has %d audio tracks, want 1", len(got))
	}
}

func TestAnIntroBesideTheOpeningIsNotSkipped(t *testing.T) {
	chapters := func(titles ...string) (out []Chapter) {
		for i, title := range titles {
			start := float64(i * 90)
			out = append(out, Chapter{Title: title, Start: start, End: start + 90, Kind: chapterKind(title)})
		}
		dropLookalikes(out)
		return out
	}
	for _, c := range []struct {
		titles []string
		kinds  []string
	}{
		{[]string{"Intro", "OP", "Part A", "ED", "Outro"}, []string{"", "op", "", "ed", ""}},
		{[]string{"Intro", "Opening Theme", "Credits"}, []string{"", "op", "ed"}},
		{[]string{"Intro", "Part A", "Credits", "Preview"}, []string{"op", "", "ed", "preview"}},
		{[]string{"OP1", "OP2", "Ending"}, []string{"op", "op", "ed"}},
	} {
		for i, got := range chapters(c.titles...) {
			if got.Kind != c.kinds[i] {
				t.Errorf("%v: %q is %q, want %q", c.titles, got.Title, got.Kind, c.kinds[i])
			}
		}
	}
}

func TestSubtitleTimesAreOneClock(t *testing.T) {
	ffmpeg, _ := binaries(t)
	clip := testMKV(t, ffmpeg, 12)
	late := filepath.Join(t.TempDir(), "late.mkv")
	if out, err := exec.Command(ffmpeg, "-hide_banner", "-loglevel", "error", "-y", "-itsoffset", "0.021", "-i", clip,
		"-map", "0", "-c", "copy", "-copyts", late).CombinedOutput(); err != nil {
		t.Fatalf("%v: %s", err, out)
	}
	dir := t.TempDir()
	info := &MediaInfo{Subtitles: []Stream{{Index: 2, Codec: "ass"}}}
	s := &Session{Source: "http://127.0.0.1/torrents/1/stream/0", Info: info, dir: dir, liveSubs: true}
	args := s.subtitleArgs(0, 0)
	for i, a := range args {
		switch a {
		case s.Source:
			args[i] = late
		case "http,https,httpproxy,tls,tcp":
			args[i] = "file"
		}
	}
	for i := 0; i < len(args); i++ {
		if strings.HasPrefix(args[i], "-reconnect") {
			args = append(args[:i], args[i+2:]...)
			i--
		}
	}
	live := exec.Command(ffmpeg, args...)
	live.Dir = dir
	if out, err := live.CombinedOutput(); err != nil {
		t.Fatalf("%v: %s", err, out)
	}
	subs := NewSubtitles(ffmpeg)
	path, err := subs.MergeLive(dir, 2, "ass")
	if err != nil {
		t.Fatal(err)
	}
	want := dialogueLines(path)
	if want == 0 {
		t.Fatal("no live lines")
	}
	ctx := t.Context()
	if err := subs.ReadNear(ctx, late, dir, 2, "ass", 2); err != nil {
		t.Fatal(err)
	}
	if got := dialogueLines(path); got != want {
		text, _ := os.ReadFile(path)
		t.Errorf("after the near read there are %d lines, want %d\n%s", got, want, text)
	}
	if _, err := subs.Extract(ctx, late, dir, 2, "ass", false); err != nil {
		t.Fatal(err)
	}
	old := time.Now().Add(-time.Hour)
	os.Chtimes(path, old, old)
	if _, err := subs.Extract(ctx, late, dir, 2, "ass", false); err != nil {
		t.Fatal(err)
	}
	if got := dialogueLines(path); got != want {
		text, _ := os.ReadFile(path)
		t.Errorf("after Extract there are %d lines, want %d\n%s", got, want, text)
	}
	if err := subs.ReadWhole(ctx, late, dir, 2, "ass"); err != nil {
		t.Fatal(err)
	}
	if got := dialogueLines(path); got != want {
		text, _ := os.ReadFile(path)
		t.Errorf("after the whole read there are %d lines, want %d\n%s", got, want, text)
	}
}
