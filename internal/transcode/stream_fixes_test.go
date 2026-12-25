package transcode

import (
	"bytes"
	"context"
	"encoding/binary"
	"errors"
	"fmt"
	"image"
	"image/jpeg"
	"io"
	"log/slog"
	"math"
	"net/http"
	"net/http/httptest"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"yoru/internal/sound"
)

func makeClip(t *testing.T, ffmpeg, name string, args ...string) string {
	t.Helper()
	out := filepath.Join(t.TempDir(), name)
	full := append([]string{"-y", "-hide_banner", "-loglevel", "error"}, append(args, out)...)
	if b, err := exec.Command(ffmpeg, full...).CombinedOutput(); err != nil {
		t.Fatalf("make %s: %v\n%s", name, err, b)
	}
	return out
}

func openVideo(t *testing.T, clip string, want Want) (*Session, context.Context) {
	t.Helper()
	ffmpeg, ffprobe := binaries(t)
	m := NewManager(ffmpeg, ffprobe, t.TempDir(), "libx264", slog.New(slog.DiscardHandler))
	ctx, cancel := context.WithTimeout(t.Context(), 2*time.Minute)
	t.Cleanup(cancel)
	s, err := m.OpenFor(ctx, "1-1", clip, clip, nil, want)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { m.Close(s.ID) })
	return s, ctx
}

func played(t *testing.T, s *Session, ctx context.Context, n int) string {
	t.Helper()
	if err := s.WaitSegment(ctx, n, time.Minute); err != nil {
		t.Fatalf("segment %d: %v", n, err)
	}
	init, err := os.ReadFile(s.InitPath())
	if err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(t.TempDir(), fmt.Sprint(n, ".mp4"))
	if err := os.WriteFile(path, append(init, segmentBytes(t, s, n)...), 0o644); err != nil {
		t.Fatal(err)
	}
	return path
}

func TestTheEncoderIsAskedForTheRightThings(t *testing.T) {
	video := func(codec string, depth int, base, avg string) *MediaInfo {
		return &MediaInfo{Container: "matroska,webm", Duration: 60, Audio: []Stream{{Codec: "aac", Channels: 2}},
			Video: &Stream{Codec: codec, BitDepth: depth, Width: 1920, Height: 1080, FPS: frameRate(avg, base), WrittenFPS: writtenRate(base, avg, false)}}
	}
	for _, c := range []struct {
		codec string
		depth int
		want  bool
	}{{"h264", 8, true}, {"h264", 10, false}, {"hevc", 10, true}, {"av1", 10, true}} {
		s := &Session{Info: video(c.codec, c.depth, "24/1", "24/1"), Plan: Plan{VideoCodec: "h264_nvenc"}}
		if got := s.canDecodeInHardware(); got != c.want {
			t.Errorf("%d-bit %s read by the graphics card: %v, want %v", c.depth, c.codec, got, c.want)
		}
	}

	gop := func(base, avg string) string {
		args := (&Session{Info: video("hevc", 10, base, avg), Plan: Plan{VideoCodec: "h264_nvenc"}}).videoArgs(0)
		return args[slices.Index(args, "-g")+1]
	}
	for _, c := range []struct{ base, avg, want string }{
		{"24000/1001", "24000/1001", "144"},
		{"30000/1001", "24000/1001", "180"},
		{"25/1", "122/5", "150"},
		{"122/5", "122/5", "147"},
	} {
		if got := gop(c.base, c.avg); got != c.want {
			t.Errorf("%s written, %s on average: a keyframe every %s pictures, want %s", c.base, c.avg, got, c.want)
		}
	}

	if fields, whole := writtenRate("50/1", "25/1", true), writtenRate("60/1", "24/1", false); fields != 25 || whole != 60 {
		t.Errorf("written at %v for a TV recording and %v for an uneven film, want 25 and 60", fields, whole)
	}

	sliced := &Session{Source: "a.mkv", Info: video("h264", 8, "24/1", "24/1"), Plan: Plan{VideoCopy: true}, starts: []float64{0, 6.0061234}, Segments: 2}
	if args := strings.Join(sliced.args(&run{from: 1}), " "); !strings.Contains(args, "-ss 6.006123 ") {
		t.Errorf("the seek lost the keyframe's place: %s", args)
	}
}

func TestACoverStoredFirstIsNotPlayed(t *testing.T) {
	ffmpeg, ffprobe := binaries(t)
	clip := makeClip(t, ffmpeg, "cover.mp4",
		"-f", "lavfi", "-i", "color=c=red:s=320x320:d=1:r=1", "-f", "lavfi", "-i", "testsrc2=size=640x360:rate=24:duration=4",
		"-f", "lavfi", "-i", "sine=duration=4", "-map", "0:v", "-map", "1:v", "-map", "2:a",
		"-c:v:0", "png", "-frames:v:0", "1", "-c:v:1", "libx264", "-preset", "ultrafast", "-pix_fmt:v:1", "yuv420p",
		"-c:a", "aac", "-disposition:v:0", "attached_pic")
	coverFirst(t, clip)
	s, ctx := openVideo(t, clip, Want{})
	out, err := exec.Command(ffprobe, "-v", "error", "-select_streams", "v:0", "-show_entries", "stream=width,height",
		"-of", "csv=p=0", played(t, s, ctx, 0)).Output()
	if got := strings.TrimSpace(string(out)); err != nil || got != "640,360" {
		t.Errorf("the page gets a %s picture (%v), want the episode's 640,360", got, err)
	}

	dir := t.TempDir()
	os.MkdirAll(filepath.Join(dir, "tiles"), 0o755)
	th := NewThumbnails(t.Context(), ffmpeg, slog.New(slog.DiscardHandler))
	if err := th.seekBatchTiles(ctx, clip, dir, PlanSheet(4), 90, []int{0}); err != nil {
		t.Fatal(err)
	}
	r, g, b, _ := decodeJPEG(tilePath(dir, 0)).At(80, 45).RGBA()
	if r>>8 > 200 && g>>8 < 60 && b>>8 < 60 {
		t.Error("the preview shows the cover")
	}
}

func coverFirst(t *testing.T, clip string) {
	t.Helper()
	file, err := os.ReadFile(clip)
	if err != nil {
		t.Fatal(err)
	}
	moov, err := box(file, "moov")
	if err != nil {
		t.Fatal(err)
	}
	var first, rest []byte
	for at := 0; at < len(moov); {
		size := int(binary.BigEndian.Uint32(moov[at:]))
		if kind := string(moov[at+4 : at+8]); kind == "mvhd" || kind == "udta" {
			first = append(first, moov[at:at+size]...)
		} else {
			rest = append(rest, moov[at:at+size]...)
		}
		at += size
	}
	copy(moov, append(first, rest...))
	if err := os.WriteFile(clip, file, 0o644); err != nil {
		t.Fatal(err)
	}
}

func TestATVRecordingPlays(t *testing.T) {
	ffmpeg, _ := binaries(t)
	clip := makeClip(t, ffmpeg, "tv.ts", "-f", "lavfi", "-i", "testsrc2=size=320x240:rate=24:duration=8",
		"-f", "lavfi", "-i", "sine=sample_rate=48000:duration=8", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", "-c:a", "aac")
	s, ctx := openVideo(t, clip, Want{})
	if !s.Plan.AudioCopy {
		t.Fatalf("plan %+v, want the sound copied", s.Plan)
	}
	played(t, s, ctx, 0)
}

func TestTheLastHalfSecondIsKept(t *testing.T) {
	ffmpeg, ffprobe := binaries(t)
	clip := makeClip(t, ffmpeg, "tail.mp4", "-f", "lavfi", "-i", "testsrc2=size=320x240:rate=24:duration=12.5",
		"-f", "lavfi", "-i", "sine=sample_rate=48000:duration=12.5", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv444p", "-c:a", "aac")
	s, ctx := openVideo(t, clip, Want{})
	if s.Plan.VideoCopy || s.Segments != 2 {
		t.Fatalf("plan %+v, %d segments", s.Plan, s.Segments)
	}
	for _, from := range []int{0, 1} {
		if from == 1 {
			forgetSegment(s, 1)
			s.stop()
		}
		played(t, s, ctx, 1)
		if end := segmentEnd(t, ffprobe, s, 1, "v:0"); end < 12.4 {
			t.Errorf("made from segment %d, the picture ends at %.2f of 12.5", from, end)
		}
	}
}

func TestOnlyOurOwnFoldersAreCleared(t *testing.T) {
	m := quietManager(t)
	for _, name := range []string{"1-1-1", "1-1-dev0a1b2c3d-2", "1-1-burn3--5-soft-7", "-12-3-keep-4", "Holiday videos", "2024-05", "recordings-1-2x"} {
		os.MkdirAll(filepath.Join(m.root, "hls", name), 0o755)
	}
	if n, err := m.Purge(); n != 4 || err != nil {
		t.Errorf("cleared %d folders, %v; want Yoru's 4", n, err)
	}
	for _, name := range []string{"Holiday videos", "2024-05", "recordings-1-2x"} {
		if _, err := os.Stat(filepath.Join(m.root, "hls", name)); err != nil {
			t.Errorf("%s was deleted", name)
		}
	}
}

func TestAStreamPickedUpAgainIsNotExpired(t *testing.T) {
	m := quietManager(t)
	s := seatedSession(t, m, "1-1", "a.mkv")
	s.touched = time.Now().Add(-sessionIdle - time.Second)
	if _, ok := m.Get("1-1"); !ok || m.expire("1-1", s) {
		t.Error("a stream asked for a moment ago was expired")
	}
	s.touched = time.Now().Add(-sessionIdle - time.Second)
	other := seatedSession(t, m, "1-1", "b.mkv")
	other.touched = s.touched
	if m.expire("1-1", s) {
		t.Error("the stream that took its place was expired")
	}
	if !m.expire("1-1", other) {
		t.Error("an idle stream stays")
	}
}

func TestLiveSubtitlesInABracketedFolder(t *testing.T) {
	dir := filepath.Join(t.TempDir(), "[Cache] yoru")
	os.MkdirAll(dir, 0o755)
	os.WriteFile(filepath.Join(dir, "live-2-1.ass"), []byte(testASS), 0o644)
	subs := NewSubtitles("")
	if _, err := subs.MergeLive(dir, 2, "ass"); err != nil {
		t.Fatal(err)
	}
	if n := subs.Cues(dir, 2, "ass"); n != 2 {
		t.Errorf("%d lines, want 2", n)
	}
}

func TestAFileWithoutALengthIsRefusedPlainly(t *testing.T) {
	ffmpeg, ffprobe := binaries(t)
	whole := makeClip(t, ffmpeg, "whole.h264", "-f", "lavfi", "-i", "testsrc2=size=320x240:rate=24:duration=2",
		"-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p")
	cmd := exec.Command(ffmpeg, "-v", "error", "-i", whole, "-c", "copy", "-live", "1", "-f", "matroska", "pipe:1")
	raw, err := cmd.Output()
	if err != nil {
		t.Fatal(err)
	}
	clip := filepath.Join(t.TempDir(), "live.mkv")
	os.WriteFile(clip, raw, 0o644)
	m := NewManager(ffmpeg, ffprobe, t.TempDir(), "libx264", slog.New(slog.DiscardHandler))
	if _, err := m.Open(t.Context(), "1-1", clip); !errors.Is(err, ErrNoLength) {
		t.Errorf("open: %v, want ErrNoLength", err)
	}
}

func TestAHalfReadSubtitleLineIsDropped(t *testing.T) {
	binaries(t)
	t.Setenv("YORU_FAKE_CUT", testASS+"Dialogue: 0,0:00:11.00,0:00:15.00,Default,half a li")
	dir := t.TempDir()
	path, err := NewSubtitles(os.Args[0]).Extract(t.Context(), "clip.mkv", dir, 2, "ass", false)
	if err != nil {
		t.Fatal(err)
	}
	got, _ := os.ReadFile(path)
	if bytes.Contains(got, []byte("half a li")) || !bytes.Contains(got, []byte("styled line two")) {
		t.Errorf("subtitles:\n%s", got)
	}
}

func TestHundredsOfFontsAreAllRead(t *testing.T) {
	ffmpeg, _ := binaries(t)
	dir := t.TempDir()
	font := sfnt("\x00\x01\x00\x00", bytes.Repeat([]byte{7}, 64))
	os.WriteFile(filepath.Join(dir, "f.ttf"), font, 0o644)
	args := []string{"-y", "-v", "error", "-f", "lavfi", "-i", "color=s=64x64:d=0.2:r=5"}
	const count = 250
	attachments := make([]Attachment, count)
	for i := range count {
		name := fmt.Sprintf("%s %03d.ttf", strings.Repeat("long font name ", 10), i)
		args = append(args, "-attach", "f.ttf", fmt.Sprintf("-metadata:s:t:%d", i), "mimetype=font/ttf",
			fmt.Sprintf("-metadata:s:t:%d", i), fmt.Sprintf("filename=%d.ttf", i))
		attachments[i] = Attachment{Index: i + 1, Filename: name}
	}
	cmd := exec.Command(absolute(ffmpeg), append(args, "-c:v", "libx264", "clip.mkv")...)
	cmd.Dir = dir
	if out, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("%v: %s", err, out)
	}
	fonts, err := NewSubtitles(absolute(ffmpeg)).ExtractFonts(t.Context(), filepath.Join(dir, "clip.mkv"), t.TempDir(), attachments, true)
	if err != nil || len(fonts) != count {
		t.Errorf("%d fonts of %d, %v", len(fonts), count, err)
	}
	if _, err := NewSubtitles(filepath.Join(dir, "no-ffmpeg")).ExtractFonts(t.Context(), "clip.mkv", t.TempDir(), attachments, true); err == nil {
		t.Error("an ffmpeg that never started counts as a file without fonts")
	}
}

func TestPreviewsStopAtTheExit(t *testing.T) {
	binaries(t)
	t.Setenv("YORU_FAKE_HANG", "1")
	ctx, exit := context.WithCancel(t.Context())
	th := NewThumbnails(ctx, os.Args[0], slog.New(slog.DiscardHandler))
	dir := t.TempDir()
	if !th.Generate("clip.mkv", dir, 60, 1.7, false, true) {
		t.Fatal("nothing started")
	}
	time.Sleep(200 * time.Millisecond)
	exit()
	for end := time.Now().Add(10 * time.Second); ; time.Sleep(20 * time.Millisecond) {
		th.mu.Lock()
		running, failed := len(th.running), len(th.failed)
		th.mu.Unlock()
		if running == 0 {
			if failed != 0 {
				t.Error("the exit counts as a file that can't be drawn")
			}
			return
		}
		if time.Now().After(end) {
			t.Fatal("ffmpeg outlived the exit")
		}
	}
}

func clusterBytes(at time.Duration, size int) []byte {
	body := []byte{0xE7, 0x84}
	body = binary.BigEndian.AppendUint32(body, uint32(at.Milliseconds()))
	body = append(body, 0xA3)
	body = append(body, bytes.Repeat([]byte{0x55}, size-len(body))...)
	head := append(slices.Clone(mkvClusterID), 0x08, 0, 0, 0)
	binary.BigEndian.PutUint32(head[4:], uint32(size)|0x10000000)
	return append(head, body...)
}

type countedReads struct {
	r    io.ReaderAt
	read int64
}

func (c *countedReads) ReadAt(p []byte, off int64) (int, error) {
	n, err := c.r.ReadAt(p, off)
	c.read += int64(n)
	return n, err
}

func TestTheScanJumpsFromClusterToCluster(t *testing.T) {
	var file []byte
	const each = 6 << 20
	for i := range 6 {
		body := clusterBytes(time.Duration(i)*time.Second, each)
		copy(body[each/2:], clusterBytes(time.Hour, 64))
		file = append(file, body...)
	}
	r := &countedReads{r: bytes.NewReader(file)}
	got, reached := scanClusters(t.Context(), r, Span{0, int64(len(file))}, 1_000_000)
	if len(got) != 6 || reached != int64(len(file)) {
		t.Fatalf("%d clusters up to %d of %d, want 6", len(got), reached, len(file))
	}
	for i, c := range got {
		if c.time != float64(i) || c.at != int64(i)*(each+8) || c.end != c.at+each+8 {
			t.Errorf("cluster %d: %+v", i, c)
		}
	}
	if r.read > each {
		t.Errorf("read %d MB of a %d MB file", r.read>>20, len(file)>>20)
	}
	half, reached := scanClusters(t.Context(), bytes.NewReader(file), Span{0, 2*each + 100}, 1_000_000)
	if len(half) != 3 || reached != 2*each+100 {
		t.Errorf("%d clusters up to %d, want the 3 that begin there", len(half), reached)
	}
}

func TestPreviewsGoOnWhileThereIsMoreOnDisk(t *testing.T) {
	ffmpeg, _ := binaries(t)
	clip := makeClip(t, ffmpeg, "long.mkv", "-f", "lavfi", "-i", "testsrc2=size=160x90:rate=5:duration=300",
		"-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", "-g", "10", "-cluster_time_limit", "2000")
	st, err := os.Stat(clip)
	if err != nil {
		t.Fatal(err)
	}
	th := NewThumbnails(t.Context(), ffmpeg, slog.New(slog.DiscardHandler))
	dir, have := t.TempDir(), []Span{{0, st.Size()}}
	for pass := range 2 {
		if !th.Fill(clip, dir, 300, 16.0/9, false, have) {
			t.Fatalf("pass %d did not start though most previews are missing", pass+1)
		}
		for end := time.Now().Add(time.Minute); ; time.Sleep(20 * time.Millisecond) {
			th.mu.Lock()
			busy := len(th.running) > 0
			th.mu.Unlock()
			if !busy {
				break
			}
			if time.Now().After(end) {
				t.Fatal("the pass never ended")
			}
		}
	}
	if n := strings.Count(readPartial(dir), "1"); n <= tilesPerPass {
		t.Errorf("%d previews after two passes, want more than one pass makes", n)
	}
}

func TestChooseAudioSkipsCommentaryAndOtherDubs(t *testing.T) {
	for name, c := range map[string]struct {
		tracks    []Stream
		sub, dubb int
	}{
		"commentary first": {[]Stream{{Language: "jpn", Title: "Commentary"}, {Language: "jpn"}, {Language: "eng", Title: "Cast commentary"}, {Language: "eng"}}, 1, 3},
		"the default one":  {[]Stream{{Language: "jpn", Title: "2.0"}, {Language: "jpn", Title: "5.1", Default: true}, {Language: "eng"}}, 1, 2},
		"a Chinese show":   {[]Stream{{Language: "eng", Default: true}, {Language: "chi"}}, 1, 0},
		"only English":     {[]Stream{{Language: "eng"}, {Language: "eng", Title: "English 5.1", Default: true}}, 1, 1},
		"English comments": {[]Stream{{Language: "jpn", Default: true}, {Language: "eng", Title: "Commentary"}}, 0, 0},
	} {
		if got := ChooseAudio(&MediaInfo{Audio: c.tracks}, "sub"); got != c.sub {
			t.Errorf("%s: sub picked %d, want %d", name, got, c.sub)
		}
		if got := ChooseAudio(&MediaInfo{Audio: c.tracks}, "dub"); got != c.dubb {
			t.Errorf("%s: dub picked %d, want %d", name, got, c.dubb)
		}
	}
}

func TestAnEarlyOpenWaitsForTheEncoder(t *testing.T) {
	ffmpeg, ffprobe := binaries(t)
	convert := makeClip(t, ffmpeg, "convert.mkv", "-f", "lavfi", "-i", "testsrc2=size=160x120:rate=24:duration=3", "-c:v", "mpeg4")
	m := NewManager(ffmpeg, ffprobe, t.TempDir(), "libx264", slog.New(slog.DiscardHandler))
	settled := m.Settling()
	copied := testMKV(t, ffmpeg, 6)
	began := time.Now()
	if _, err := m.Open(t.Context(), "2-1", copied); err != nil {
		t.Fatal(err)
	}
	if time.Since(began) > toolsWait-time.Second {
		t.Error("a file that needs no converting waited too")
	}
	go func() {
		time.Sleep(700 * time.Millisecond)
		m.SetEncoder("h264_nvenc")
		m.SetToneMapper("zscale")
		settled()
	}()
	s, err := m.Open(t.Context(), "1-1", convert)
	if err != nil {
		t.Fatal(err)
	}
	if s.encoder != "h264_nvenc" || s.Plan.VideoCodec != "h264_nvenc" || s.toneMapper != "zscale" {
		t.Errorf("opened with %s, %q, plan %s; want what the check found", s.encoder, s.toneMapper, s.Plan.VideoCodec)
	}
	m.closeAll()
}

func TestAReplacedFileIsReadAgain(t *testing.T) {
	ffmpeg, ffprobe := binaries(t)
	short, long := testMKV(t, ffmpeg, 6), testMKV(t, ffmpeg, 14)
	file := filepath.Join(t.TempDir(), "Show - 01.mkv")
	put := func(from string) {
		if err := copyInto(from, file); err != nil {
			t.Fatal(err)
		}
	}
	put(short)
	m := NewManager(ffmpeg, ffprobe, t.TempDir(), "libx264", slog.New(slog.DiscardHandler))
	t.Cleanup(m.closeAll)
	first, err := m.Open(t.Context(), "1-1", file)
	if err != nil {
		t.Fatal(err)
	}
	if again, err := m.Open(t.Context(), "1-1", file); err != nil || again != first {
		t.Fatalf("the same file opened a second stream: %v", err)
	}
	put(long)
	now, err := m.Open(t.Context(), "1-1", file)
	if err != nil {
		t.Fatal(err)
	}
	if now == first || now.Info.Duration < 13 {
		t.Errorf("the new file plays with the old one's details: %.0f s", now.Info.Duration)
	}
}

func TestAPieceStillBeingWrittenWaits(t *testing.T) {
	s := &Session{dir: t.TempDir(), Segments: 3, Info: &MediaInfo{Duration: 18}, log: slog.New(slog.DiscardHandler)}
	r := &run{from: 0, began: time.Now().Add(-time.Second), exited: make(chan struct{})}
	s.run, s.headTo = r, -1
	moof := mp4Box("moof", mp4Box("mfhd", make([]byte, 8)))
	mdat := mp4Box("mdat", make([]byte, 4000))
	for _, n := range []int{0, 2} {
		os.WriteFile(s.SegmentPath(n), slices.Concat(moof, mdat[:100]), 0o644)
		if s.whole(n) {
			t.Errorf("piece %d counts as finished with most of it missing", n)
		}
		os.WriteFile(s.SegmentPath(n), slices.Concat(moof, mdat), 0o644)
		if !s.whole(n) {
			t.Errorf("piece %d is finished and still waits", n)
		}
	}
}

func TestAFileCutShortSaysSo(t *testing.T) {
	ffmpeg, _ := binaries(t)
	whole := makeClip(t, ffmpeg, "whole.mkv", "-f", "lavfi", "-i", "testsrc2=size=640x360:rate=24:duration=60",
		"-f", "lavfi", "-i", "sine=sample_rate=48000:duration=60", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", "-g", "48", "-c:a", "aac")
	raw, err := os.ReadFile(whole)
	if err != nil {
		t.Fatal(err)
	}
	file := filepath.Join(t.TempDir(), "Show - 01.mkv")
	os.WriteFile(file, raw[:len(raw)/2], 0o644)
	s, ctx := openVideo(t, file, Want{})
	began := time.Now()
	if err := s.WaitSegment(ctx, s.Segments-2, 30*time.Second); !errors.Is(err, ErrCutOff) {
		t.Fatalf("a piece past the break: %v, want ErrCutOff", err)
	}
	if err := s.WaitSegment(ctx, s.Segments-1, 30*time.Second); !errors.Is(err, ErrCutOff) || s.running() {
		t.Errorf("a later piece: %v, running %v", err, s.running())
	}
	if took := time.Since(began); took > 20*time.Second {
		t.Errorf("took %s to say so", took)
	}
	if _, err := s.WaitInit(ctx, s.Segments-2, 30*time.Second); err != nil {
		t.Errorf("the header, resumed past the break: %v", err)
	}
	if err := s.WaitSegment(ctx, 1, 30*time.Second); err != nil {
		t.Errorf("a piece before the break: %v", err)
	}
	if err := os.WriteFile(file, raw, 0o644); err != nil {
		t.Fatal(err)
	}
	if err := s.WaitSegment(ctx, s.Segments-2, 30*time.Second); err != nil {
		t.Errorf("once the copy is whole: %v", err)
	}
}

func TestADriveThatComesBackPlaysOn(t *testing.T) {
	ffmpeg, _ := binaries(t)
	file := testMKV(t, ffmpeg, 20)
	s, ctx := openVideo(t, file, Want{})
	away := file + ".away"
	if err := os.Rename(file, away); err != nil {
		t.Fatal(err)
	}
	var err error
	for range failedPasses {
		err = s.WaitSegment(ctx, 1, 20*time.Second)
	}
	if !errors.Is(err, ErrSourceLost) {
		t.Fatalf("with the drive gone: %v, want ErrSourceLost", err)
	}
	if err := os.Rename(away, file); err != nil {
		t.Fatal(err)
	}
	if err := s.WaitSegment(ctx, 1, 30*time.Second); err != nil {
		t.Errorf("with the drive back: %v", err)
	}
	if err := s.missing(1); errors.Is(err, ErrSourceLost) {
		t.Error("the drive still counts as gone")
	}
}

func TestEveryViewerLearnsOfANewHeader(t *testing.T) {
	ffmpeg, _ := binaries(t)
	s, ctx := openVideo(t, twoTrackClip(t, ffmpeg), Want{})
	if list := s.Playlist(); strings.Contains(list, "?g=") {
		t.Errorf("a fresh playlist is marked: %s", list)
	}
	if _, err := s.WaitInit(ctx, 0, time.Minute); err != nil {
		t.Fatal(err)
	}
	s.ServedInit()
	if s.Outdated(0) {
		t.Fatal("the header just sent is old already")
	}
	s.SetSound(sound.Options{Voice: "high"})
	if !s.Outdated(0) {
		t.Error("a viewer with the old header is not told")
	}
	list := s.Playlist()
	if !strings.Contains(list, `URI="init.mp4?g=1"`) || !strings.Contains(list, "\n0.mp4?g=1\n") {
		t.Errorf("the new playlist: %s", list)
	}
	s.ServedInit()
	if !s.Outdated(0) || s.Outdated(1) {
		t.Error("one viewer reloading cleared it for the other")
	}
	s.SetSound(sound.Options{Voice: "medium"})
	if s.Outdated(1) {
		t.Error("the same format reloads every viewer")
	}
	s.SetAudioTrack(1)
	if s.Outdated(1) {
		t.Error("another track converted the same way reloads every viewer")
	}
	s.SetSound(sound.Options{})
	if !s.Outdated(1) {
		t.Error("a copied track kept the old header")
	}
	s.ServedInit()
	s.SetAudioTrack(0)
	if !s.Outdated(2) {
		t.Error("another copied track kept the old header")
	}
}

func TestTheShapeOfAnAnamorphicPicture(t *testing.T) {
	ffmpeg, ffprobe := binaries(t)
	clip := makeClip(t, ffmpeg, "dvd.mkv", "-f", "lavfi", "-i", "testsrc2=size=720x480:rate=24:duration=1",
		"-vf", "setsar=32/27", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p")
	info, err := NewProber(ffprobe).Probe(t.Context(), clip)
	if err != nil {
		t.Fatal(err)
	}
	if got := info.Video.Aspect(); math.Abs(got-16.0/9) > 0.01 {
		t.Errorf("a wide DVD is %.3f wide to high, want 1.778", got)
	}
	for ratio, want := range map[string]float64{"": 1, "N/A": 1, "0:1": 1, "1:0": 1, "1:1": 1, "4:3": 4.0 / 3} {
		if got := pixelShape(ratio); got != want {
			t.Errorf("%q: %v, want %v", ratio, got, want)
		}
	}
}

func TestAPreviewSheetOfAnotherGridIsMadeAgain(t *testing.T) {
	dir, th := t.TempDir(), NewThumbnails(t.Context(), "", slog.New(slog.DiscardHandler))
	plan := PlanSheet(1450)
	draw := func() {
		var out bytes.Buffer
		jpeg.Encode(&out, image.NewGray(image.Rect(0, 0, plan.Columns*thumbWidth, plan.Rows*tileHeight(16.0/9))), nil)
		if err := os.WriteFile(sheetPath(dir), out.Bytes(), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	draw()
	if _, ready := th.Read(dir, 1450, 16.0/9); !ready {
		t.Error("the sheet made for this length is refused")
	}
	if _, ready := th.Read(dir, 1420, 16.0/9); ready {
		t.Error("a sheet of 13 columns is read as one of 12")
	}
	if SheetFile(dir) != "" {
		t.Error("the scrambled sheet is still there")
	}
}

func TestTheIndexIsAwaitedWhileTheFileArrives(t *testing.T) {
	ffmpeg, _ := binaries(t)
	raw, err := os.ReadFile(testMKV(t, ffmpeg, 20))
	if err != nil {
		t.Fatal(err)
	}
	was := keyframeIndexWait
	keyframeIndexWait = 300 * time.Millisecond
	t.Cleanup(func() { keyframeIndexWait = was })
	engine := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Method == http.MethodGet {
			select {
			case <-time.After(35 * time.Millisecond):
			case <-r.Context().Done():
				return
			}
		}
		http.ServeContent(w, r, "clip.mkv", time.Time{}, bytes.NewReader(raw))
	}))
	t.Cleanup(engine.Close)
	m := quietManager(t)
	info := &MediaInfo{Container: "matroska,webm", Duration: 20}
	index := func() []float64 {
		return m.indexKeyframes(t.Context(), "1-1", info, Plan{VideoCopy: true}, engine.URL)
	}
	var arrived atomic.Int64
	m.OnArriving(func(context.Context, string) int64 { return arrived.Load() })
	if index() != nil {
		t.Fatal("the index came within one wait; the test proves nothing")
	}
	m.OnArriving(func(context.Context, string) int64 { return arrived.Add(1 << 20) })
	if index() == nil {
		t.Error("the index was given up while the file was arriving")
	}
}

func TestALongJumpStartsItsOwnPass(t *testing.T) {
	ffmpeg, _ := binaries(t)
	clip := makeClip(t, ffmpeg, "jump.mkv", "-f", "lavfi", "-i", "testsrc2=size=160x90:rate=24:duration=240",
		"-f", "lavfi", "-i", "sine=sample_rate=48000:duration=240", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", "-g", "48", "-c:a", "aac")
	s, ctx := openVideo(t, clip, Want{})
	if err := s.WaitSegment(ctx, 9, time.Minute); err != nil {
		t.Fatal(err)
	}
	s.advanceHead()
	s.mu.Lock()
	n := s.headTo + 4
	s.mu.Unlock()
	if shouldRestart(n, 0, n-4, true) {
		t.Fatal("the jump is far enough to restart by itself")
	}
	began := time.Now()
	if err := s.WaitSegment(ctx, n, time.Minute); err != nil {
		t.Fatal(err)
	}
	if took := time.Since(began); took > 6*time.Second {
		t.Errorf("a jump to piece %d took %s", n, took.Round(100*time.Millisecond))
	}
	s.mu.Lock()
	from := s.headFrom
	s.mu.Unlock()
	if err := s.WaitSegment(ctx, n+1, time.Minute); err != nil {
		t.Fatal(err)
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.headFrom != from {
		t.Error("the piece after it started yet another pass")
	}
}
