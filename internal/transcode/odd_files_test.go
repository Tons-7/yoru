package transcode

import (
	"fmt"
	"image"
	"log/slog"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"yoru/internal/sound"
)

func joinedSegment(t *testing.T, s *Session, n int) string {
	t.Helper()
	init, err := os.ReadFile(s.InitPath())
	if err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(t.TempDir(), "joined.mp4")
	if err := os.WriteFile(path, append(init, segmentBytes(t, s, n)...), 0o644); err != nil {
		t.Fatal(err)
	}
	return path
}

func TestAMixedFrameRateKeepsItsFastScenes(t *testing.T) {
	ffmpeg, ffprobe := binaries(t)
	clip := makeClip(t, ffmpeg, "mixed.mkv",
		"-f", "lavfi", "-i", "testsrc2=size=320x180:rate=24:duration=33", "-f", "lavfi", "-i", "sine=duration=24",
		"-vf", "settb=1/1000,setpts='if(lt(N,288),N/24,if(lt(N,648),12+(N-288)/60,18+(N-648)/24))/TB'",
		"-fps_mode", "vfr", "-enc_time_base", "1:1000", "-metadata:s:v", "NUMBER_OF_FRAMES=792",
		"-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p10le", "-c:a", "aac")
	for _, tt := range []struct {
		want  Want
		fast  int
		first int
	}{{Want{}, 360, 0}, {Want{}, 360, 2}, {Want{Height: 180, Rate: 100_000}, 144, 0}} {
		s, ctx := openVideo(t, clip, tt.want)
		if !s.Info.Video.UnevenRate || s.Plan.VideoCopy {
			t.Fatalf("uneven %v, plan %+v", s.Info.Video.UnevenRate, s.Plan)
		}
		for n := tt.first; n < 4; n++ {
			if err := s.WaitSegment(ctx, n, time.Minute); err != nil {
				t.Fatal(err)
			}
		}
		for n, frames := range map[int]int{2: tt.fast, 3: 144} {
			out, err := exec.Command(ffprobe, "-v", "error", "-select_streams", "v", "-show_entries", "packet=pts_time",
				"-of", "csv=p=0", joinedSegment(t, s, n)).Output()
			if err != nil {
				t.Fatal(err)
			}
			times := strings.Fields(string(out))
			if got := len(times); got < frames || got > frames+2 {
				t.Errorf("want %+v from %d: segment %d holds %d frames, want %d", tt.want, tt.first, n, got, frames)
			}
			if at := fmt.Sprintf("%d.0", n*6); len(times) == 0 || !strings.HasPrefix(times[0], at) {
				t.Errorf("want %+v from %d: segment %d starts at %v, want %s", tt.want, tt.first, n, times[:min(1, len(times))], at)
			}
		}
	}
}

func TestOnlyAnUnevenFileIsConvertedAtItsOwnPace(t *testing.T) {
	stats := func(frames string) map[string]string { return map[string]string{"NUMBER_OF_FRAMES-eng": frames} }
	for _, tt := range []struct {
		name    string
		written float64
		seconds float64
		tags    map[string]string
		want    bool
	}{
		{"even", 23.976, 1420.002, stats("34046"), false},
		{"a 30 fps opening", 23.976, 1420.002, stats("34580"), true},
		{"24 fps called 30", 29.97, 1420.002, stats("34046"), true},
		{"a short even clip", 24, 5, stats("121"), false},
		{"no count", 23.976, 1420.002, nil, false},
		{"a broken count", 23.976, 1420.002, stats("many"), false},
		{"no length", 23.976, 0, stats("34046"), false},
	} {
		if got := unevenRate(tt.written, tt.seconds, tt.tags); got != tt.want {
			t.Errorf("%s: %v, want %v", tt.name, got, tt.want)
		}
	}
	for _, tt := range []struct {
		codec  string
		uneven bool
		rate   int
		want   bool
	}{
		{"h264_nvenc", true, 0, true}, {"av1_nvenc", true, 0, true}, {"libx264", true, 0, true},
		{"h264_nvenc", false, 0, false}, {"libx264", false, 0, false},
		{"h264_nvenc", true, 3_000_000, false}, {"h264_amf", true, 0, false}, {"h264_qsv", true, 0, false},
	} {
		s := &Session{Segments: 10, Plan: Plan{VideoCodec: tt.codec, MaxRate: tt.rate},
			Info: &MediaInfo{Video: &Stream{Codec: "hevc", WrittenFPS: 24, UnevenRate: tt.uneven}}}
		args := strings.Join(s.videoArgs(0), " ")
		if got := strings.Contains(args, "-fps_mode vfr -enc_time_base 1:90000"); got != tt.want {
			t.Errorf("%+v: %s", tt, args)
		}
		if usesHardware(tt.codec) && strings.Contains(args, "-forced-idr 1") != tt.want {
			t.Errorf("%+v: the cuts must be forced on time exactly when the rate is free: %s", tt, args)
		}
	}
}

func TestALinkedOpeningIsNotTheStartOfTheEpisode(t *testing.T) {
	ffmpeg, ffprobe := binaries(t)
	type mark struct {
		title    string
		from, to int
	}
	for _, tt := range []struct {
		name    string
		marks   []mark
		opening string
	}{
		{"linked after a prologue", []mark{{"Prologue", 0, 40}, {"Opening", 0, 60}, {"Part A", 40, 80}, {"Ending", 80, 110}}, ""},
		{"linked at the very start", []mark{{"Opening", 0, 60}, {"Part A", 0, 80}, {"Ending", 80, 110}}, ""},
		{"a real opening at the start", []mark{{"Opening", 0, 60}, {"Part A", 60, 80}, {"Ending", 80, 110}}, "op"},
	} {
		meta := ";FFMETADATA1\n"
		for _, m := range tt.marks {
			meta += fmt.Sprintf("[CHAPTER]\nTIMEBASE=1/1\nSTART=%d\nEND=%d\ntitle=%s\n", m.from, m.to, m.title)
		}
		ini := filepath.Join(t.TempDir(), "chapters.ini")
		if err := os.WriteFile(ini, []byte(meta), 0o644); err != nil {
			t.Fatal(err)
		}
		clip := makeClip(t, ffmpeg, "clip.mkv", "-f", "lavfi", "-i", "testsrc2=size=160x90:rate=5:duration=110",
			"-i", ini, "-map_metadata", "1", "-c:v", "libx264", "-preset", "ultrafast")
		info, err := NewProber(ffprobe).Probe(t.Context(), clip)
		if err != nil {
			t.Fatal(err)
		}
		if len(info.Chapters) != len(tt.marks) {
			t.Fatalf("%s: ffprobe lists %+v", tt.name, info.Chapters)
		}
		for i, c := range info.Chapters {
			if want := map[string]string{"Opening": tt.opening, "Ending": "ed"}[c.Title]; c.Kind != want {
				t.Errorf("%s: chapter %d %q is %q, want %q", tt.name, i, c.Title, c.Kind, want)
			}
		}
	}
}

func TestFullColourH264IsCopiedOnlyWhereItPlays(t *testing.T) {
	ffmpeg, ffprobe := binaries(t)
	for _, tt := range []struct {
		pixels, caps string
		copied       bool
	}{
		{"yuv420p", "", true}, {"yuv420p", "ch2", true},
		{"yuv444p", "", false}, {"yuv444p", "hevc,ch2", false}, {"yuv444p", "h264-444,ch2", true},
		{"yuv422p", "hevc,ch2", false}, {"yuv422p", "h264-444,ch2", true},
	} {
		clip := makeClip(t, ffmpeg, "clip.mkv", "-f", "lavfi", "-i", "testsrc2=size=160x90:rate=5:duration=1",
			"-c:v", "libx264", "-pix_fmt", tt.pixels)
		info, err := NewProber(ffprobe).Probe(t.Context(), clip)
		if err != nil {
			t.Fatal(err)
		}
		if plan := planFor(info, softwareEncoder, 0, sound.Options{}, ParseCaps(tt.caps)); plan.VideoCopy != tt.copied {
			t.Errorf("%s for a device with %q: %+v", tt.pixels, tt.caps, plan)
		}
	}
}

func TestDiscSubtitlesKeepTheirShapeOnACroppedFilm(t *testing.T) {
	ffmpeg, ffprobe := binaries(t)
	sup := filepath.Join(t.TempDir(), "box.sup")
	if err := os.WriteFile(sup, boxSup(), 0o644); err != nil {
		t.Fatal(err)
	}
	for _, tt := range []struct{ size, shown string }{{"1280x536", "1280x720"}, {"960x720", "1280x720"}, {"1280x720", "1280x720"}} {
		clip := makeClip(t, ffmpeg, "film.mkv", "-f", "lavfi", "-i", "color=gray:size="+tt.size+":rate=10:duration=4", "-i", sup,
			"-map", "0:v", "-map", "1:s", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", "-c:s", "copy")
		m := NewManager(ffmpeg, ffprobe, t.TempDir(), softwareEncoder, slog.New(slog.DiscardHandler))
		s, err := m.OpenBurned(t.Context(), "1-1-burn1-0", clip, clip, Burn{Pictures: 1}, Want{})
		if err != nil {
			t.Fatal(err)
		}
		if err := s.WaitSegment(t.Context(), 0, time.Minute); err != nil {
			t.Fatal(err)
		}
		joined := joinedSegment(t, s, 0)
		m.Close(s.ID)
		frame, err := exec.Command(ffmpeg, "-hide_banner", "-loglevel", "error", "-i", joined, "-ss", "1.5", "-frames:v", "1",
			"-pix_fmt", "gray", "-f", "rawvideo", "-").Output()
		if err != nil {
			t.Fatal(err)
		}
		if len(frame) != 1280*720 {
			t.Fatalf("%s: %d pixels sent, want %s", tt.size, len(frame), tt.shown)
		}
		high, wide := 0, 0
		for y := range 720 {
			if frame[y*1280+640] > 220 {
				high++
			}
		}
		for x := range 1280 {
			if frame[630*1280+x] > 220 {
				wide++
			}
		}
		if high < 58 || high > 62 || wide < 298 || wide > 302 {
			t.Errorf("%s: the 300x60 subtitle came out %dx%d", tt.size, wide, high)
		}
	}
}

func TestOnlyADiscSizedCanvasAddsBars(t *testing.T) {
	for _, tt := range []struct {
		name   string
		video  Stream
		canvas [2]int
		want   bool
	}{
		{"cropped film", Stream{Width: 1920, Height: 804}, [2]int{1920, 1080}, true},
		{"cropped film, canvas not known yet", Stream{Width: 1920, Height: 804}, [2]int{}, true},
		{"4:3 in high definition", Stream{Width: 1440, Height: 1080}, [2]int{1920, 1080}, true},
		{"ordinary episode", Stream{Width: 1920, Height: 1080}, [2]int{1920, 1080}, false},
		{"stretched pixels that fill 16:9", Stream{Width: 1440, Height: 1080, PixelShape: 4.0 / 3}, [2]int{1920, 1080}, false},
		{"a DVD", Stream{Width: 720, Height: 480, PixelShape: 8.0 / 9}, [2]int{720, 480}, false},
		{"a DVD, canvas not known yet", Stream{Width: 720, Height: 480, PixelShape: 8.0 / 9}, [2]int{}, false},
		{"canvas cut like the film", Stream{Width: 1920, Height: 804}, [2]int{1920, 804}, false},
	} {
		s := &Session{burnPictures: 2, Info: &MediaInfo{Video: &tt.video,
			Subtitles: []Stream{{Index: 2, Width: tt.canvas[0], Height: tt.canvas[1]}}}}
		if got := len(s.discFrame()) > 0; got != tt.want {
			t.Errorf("%s: bars %v, want %v", tt.name, got, tt.want)
		}
	}
}

func TestHDRPreviewsKeepTheirColours(t *testing.T) {
	ffmpeg, _ := binaries(t)
	if !canToneMap(t.Context(), ffmpeg, "zscale") {
		t.Skip("this ffmpeg has no zscale")
	}
	clip := makeClip(t, ffmpeg, "hdr.mkv", "-f", "lavfi", "-i", "color=red:size=320x180:rate=24:duration=6",
		"-vf", "format=yuv420p,zscale=tin=bt709:min=bt709:pin=bt709:rin=tv:t=smpte2084:m=bt2020nc:p=bt2020:r=tv:npl=203,format=yuv420p10le",
		"-g", "24", "-c:v", "libx265", "-preset", "ultrafast", "-x265-params", "log-level=error:transfer=smpte2084")
	st, err := os.Stat(clip)
	if err != nil {
		t.Fatal(err)
	}
	red := func(img image.Image) int {
		r, g, _, _ := img.At(20, 20).RGBA()
		return int(r>>8) - int(g>>8)
	}
	for _, tt := range []struct {
		name  string
		hdr   bool
		sheet func(string) string
		start func(th *Thumbnails, dir string, hdr bool) bool
	}{
		{"whole file", true, sheetPath, func(th *Thumbnails, dir string, hdr bool) bool {
			return th.Generate(clip, dir, 6, 16.0/9, hdr, true)
		}},
		{"still downloading", true, partialSheet, func(th *Thumbnails, dir string, hdr bool) bool {
			return th.Fill(clip, dir, 6, 16.0/9, hdr, []Span{{0, st.Size()}})
		}},
		{"as it was", false, sheetPath, func(th *Thumbnails, dir string, hdr bool) bool {
			return th.Generate(clip, dir, 6, 16.0/9, hdr, true)
		}},
	} {
		dir := t.TempDir()
		if !tt.start(NewThumbnails(t.Context(), ffmpeg, slog.New(slog.DiscardHandler)), dir, tt.hdr) {
			t.Fatalf("%s: nothing started", tt.name)
		}
		var img image.Image
		for end := time.Now().Add(time.Minute); img == nil && time.Now().Before(end); time.Sleep(50 * time.Millisecond) {
			img = decodeJPEG(tt.sheet(dir))
		}
		if img == nil {
			t.Fatalf("%s: no previews", tt.name)
		}
		if got := red(img); got > 140 != tt.hdr {
			t.Errorf("%s: red stands out by %d", tt.name, got)
		}
	}
}
