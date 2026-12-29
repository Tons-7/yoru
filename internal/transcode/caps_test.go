package transcode

import (
	"bytes"
	"context"
	"log/slog"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"yoru/internal/sound"
)

func TestPlanCopiesWhatTheDeviceDecodes(t *testing.T) {
	hevc := &MediaInfo{Video: &Stream{Codec: "hevc", BitDepth: 10}, Audio: []Stream{{Codec: "eac3", Channels: 6}}}
	for _, tt := range []struct {
		caps              string
		videoCopy, device bool
		audio             string
	}{
		{"", false, false, "aac"},
		{"hevc", false, false, "aac"},
		{"hevc-10", true, true, "aac"},
		{"hevc-10,eac3", true, true, ""},
		{"eac3", false, true, ""},
	} {
		p := planFor(hevc, "h264_nvenc", 0, sound.Options{}, ParseCaps(tt.caps))
		if p.VideoCopy != tt.videoCopy || p.ForDevice != tt.device || p.AudioCodec != tt.audio {
			t.Errorf("caps %q: copy %v, for device %v, audio %q; want %v %v %q", tt.caps, p.VideoCopy, p.ForDevice,
				p.AudioCodec, tt.videoCopy, tt.device, tt.audio)
		}
	}

	av1 := &MediaInfo{Video: &Stream{Codec: "av1", BitDepth: 10}, Audio: []Stream{{Codec: "flac", Channels: 2}}}
	if p := planFor(av1, "", 0, sound.Options{}, nil); !p.VideoCopy || !p.AudioCopy || p.ForDevice {
		t.Errorf("any browser: %+v, want both copied as before", p)
	}
	if p := planFor(av1, "", 0, sound.Options{}, ParseCaps("ch2")); p.VideoCopy || p.AudioCopy {
		t.Errorf("a device without AV1 or FLAC: %+v, want both converted", p)
	}
	if p := planFor(av1, "", 0, sound.Options{}, ParseCaps("av1-10,flac")); !p.VideoCopy || !p.AudioCopy || p.ForDevice {
		t.Errorf("a device with both: %+v", p)
	}
	truehd := &MediaInfo{Video: &Stream{Codec: "h264", BitDepth: 8}, Audio: []Stream{{Codec: "truehd", Channels: 6}}}
	if p := planFor(truehd, "", 0, sound.Options{}, ParseCaps("ch2")); p.AudioCodec != "aac" {
		t.Errorf("no FLAC here: %s", p.AudioCodec)
	}
	if p := planFor(truehd, "", 0, sound.Options{}, ParseCaps("flac,ch2")); p.AudioCodec != "flac" {
		t.Errorf("FLAC here: %s", p.AudioCodec)
	}
	h264 := &MediaInfo{Video: &Stream{Codec: "h264", BitDepth: 8}, Audio: []Stream{{Codec: "aac"}}}
	if p := planFor(h264, "", 0, sound.Options{}, ParseCaps("ch2")); !p.VideoCopy || !p.AudioCopy || p.ForDevice {
		t.Errorf("h264 and aac: %+v", p)
	}
}

func TestMP3SoundIsConverted(t *testing.T) {
	for _, video := range []string{"mpeg4", "h264"} {
		info := &MediaInfo{Video: &Stream{Codec: video, BitDepth: 8}, Audio: []Stream{{Codec: "mp3", Channels: 2}}}
		for _, caps := range []string{"", "ch2", "av1-10,hevc-10,flac,ch6"} {
			p := planFor(info, "h264_nvenc", 0, sound.Options{}, ParseCaps(caps))
			if p.AudioCopy || p.AudioCodec != "aac" || p.Channels != 2 {
				t.Errorf("%s with MP3 to %q: copied %v, %q with %d channels; want AAC stereo", video, caps, p.AudioCopy, p.AudioCodec, p.Channels)
			}
			if p.VideoCopy != (video == "h264") {
				t.Errorf("%s with MP3 to %q: picture copied %v", video, caps, p.VideoCopy)
			}
		}
	}
}

func TestChannelsFollowTheDevice(t *testing.T) {
	ac3 := Stream{Codec: "ac3", Channels: 6}
	truehd := Stream{Codec: "truehd", Channels: 8}
	for _, tt := range []struct {
		track Stream
		caps  string
		snd   sound.Options
		want  int
		args  string
	}{
		{ac3, "", sound.Options{}, 2, "-af " + sound.Stereo + " -c:a aac -b:a 192k"},
		{ac3, "ch2", sound.Options{}, 2, "-af " + sound.Stereo + " -c:a aac -b:a 192k"},
		{ac3, "ch6", sound.Options{}, 6, "-af aformat=channel_layouts=5.1 -c:a aac -b:a 384k"},
		{ac3, "ch8", sound.Options{Night: true}, 2, ""},
		{Stream{Codec: "dts", Channels: 8}, "ch8", sound.Options{}, 6, "-af aformat=channel_layouts=5.1 -c:a aac -b:a 384k"},
		{Stream{Codec: "ac3", Channels: 1}, "ch6", sound.Options{}, 2, "-ac 2 -c:a aac -b:a 192k"},
		{truehd, "", sound.Options{}, 0, "-ac 6 -c:a flac"},
		{truehd, "flac,ch2", sound.Options{}, 2, "-af " + sound.Stereo + " -c:a flac"},
		{truehd, "ch2", sound.Options{}, 2, "-af " + sound.Stereo + " -c:a aac -b:a 192k"},
		{Stream{Codec: "truehd", Channels: 6}, "", sound.Options{}, 0, "-c:a flac"},
	} {
		info := &MediaInfo{Video: &Stream{Codec: "h264", BitDepth: 8}, Audio: []Stream{tt.track}}
		s := &Session{Info: info, sound: tt.snd, caps: ParseCaps(tt.caps)}
		s.replan()
		if s.Plan.Channels != tt.want {
			t.Errorf("%s %dch to %q: %d channels, want %d", tt.track.Codec, tt.track.Channels, tt.caps, s.Plan.Channels, tt.want)
		}
		if got := strings.Join(s.audioArgs(), " "); tt.args != "" && got != tt.args {
			t.Errorf("%s %dch to %q: %s\nwant %s", tt.track.Codec, tt.track.Channels, tt.caps, got, tt.args)
		}
	}
}

func TestDataSaverSendsStereo(t *testing.T) {
	saver, middle := Want{Height: 480, Rate: 1_200_000}, Want{Height: 720, Rate: 3_000_000}
	for _, tt := range []struct {
		track  Stream
		want   Want
		copied bool
	}{
		{Stream{Codec: "aac", Channels: 6}, saver, false},
		{Stream{Codec: "eac3", Channels: 6}, saver, false},
		{Stream{Codec: "aac", Channels: 2}, saver, true},
		{Stream{Codec: "aac", Channels: 6}, middle, true},
		{Stream{Codec: "aac", Channels: 6}, Want{}, true},
	} {
		info := &MediaInfo{Video: &Stream{Codec: "h264", BitDepth: 8, Height: 1080}, Audio: []Stream{tt.track}}
		p := planWith(info, "libx264", 0, sound.Options{}, ParseCaps("ac3,eac3,ch6"), tt.want)
		if p.AudioCopy != tt.copied || !tt.copied && (p.AudioCodec != "aac" || p.Channels != 2) {
			t.Errorf("%s %dch at %dp: copied %v, %s with %d channels", tt.track.Codec, tt.track.Channels, tt.want.Height, p.AudioCopy, p.AudioCodec, p.Channels)
		}
	}
}

func TestNewestFormatTheDevicePlays(t *testing.T) {
	hevc10 := &MediaInfo{Video: &Stream{Codec: "hevc", BitDepth: 10, Height: 1080}, Audio: []Stream{{Codec: "aac", Channels: 2}}}
	both := map[string]string{"av1": "av1_nvenc", "hevc": "hevc_nvenc"}
	for _, tt := range []struct {
		caps  string
		newer map[string]string
		want  string
	}{
		{"av1,av1-hw,hevc,hevc-hw", both, "av1_nvenc"},
		{"av1,hevc,hevc-hw", both, "hevc_nvenc"},
		{"av1,hevc", both, "h264_nvenc"},
		{"av1,av1-hw", map[string]string{"hevc": "hevc_nvenc"}, "h264_nvenc"},
		{"opus", both, "h264_nvenc"},
		{"av1,av1-hw,hevc,hevc-hw", nil, "h264_nvenc"},
	} {
		p := planFor(hevc10, "h264_nvenc", 0, sound.Options{}, ParseCaps(tt.caps).withNewer(tt.newer))
		if p.VideoCopy || p.VideoCodec != tt.want {
			t.Errorf("caps %q with %v: %s (copy %v), want %s", tt.caps, tt.newer, p.VideoCodec, p.VideoCopy, tt.want)
		}
	}
	if p := planFor(hevc10, "h264_nvenc", 0, sound.Options{}, ParseCaps("av1-hw").withNewer(both)); !p.ForDevice {
		t.Error("an AV1 conversion is not marked as made for this device, so a TV would be sent it")
	}
	if p := planFor(hevc10, "h264_nvenc", 0, sound.Options{}, ParseCaps("opus")); p.ForDevice {
		t.Error("a plain H.264 conversion is marked as made for this device")
	}
	if p := planFor(hevc10, "libx264", 0, sound.Options{}, ParseCaps("av1-hw").withNewer(both)); p.VideoCodec != "libx264" {
		t.Errorf("after falling back to software: %s, want libx264", p.VideoCodec)
	}
	if p := planFor(hevc10, "h264_nvenc", 0, sound.Options{}, ParseCaps("hevc-10,av1-hw").withNewer(both)); !p.VideoCopy {
		t.Errorf("a file the device plays is still sent as it is: %+v", p)
	}

	av1 := variantID("5-1", hevc10, "h264_nvenc", ParseCaps("av1-hw").withNewer(both), Want{})
	h264 := variantID("5-1", hevc10, "h264_nvenc", ParseCaps("opus").withNewer(both), Want{})
	if av1 == h264 || av1 == "5-1" {
		t.Errorf("an AV1 conversion and an H.264 one share a variant: %s %s", av1, h264)
	}

	s := &Session{Plan: Plan{VideoCodec: "hevc_nvenc"}, encoder: "h264_nvenc", Info: hevc10}
	if args := strings.Join(s.videoArgs(0), " "); !strings.Contains(args, "-tag:v hvc1") || !strings.Contains(args, "-pix_fmt yuv420p") {
		t.Errorf("hevc args miss the Apple tag or 8-bit output: %s", args)
	}
}

func TestEveryNewerEncoderAsksForQuality(t *testing.T) {
	hevc10 := &MediaInfo{Video: &Stream{Codec: "hevc", BitDepth: 10, Height: 1080, FPS: 24}}
	for codec, want := range map[string]string{
		"hevc_qsv":          "-global_quality " + qsvHEVCQuality,
		"av1_qsv":           "-global_quality " + qsvAV1Quality,
		"hevc_amf":          "-rc cqp -qp_i " + hevcQP + " -qp_p " + hevcQP,
		"av1_amf":           "-rc cqp -qp_i " + av1QIndex + " -qp_p " + av1QIndex,
		"hevc_videotoolbox": "-b:v 5M",
		"hevc_vaapi":        "-rc_mode CQP -qp " + hevcQP,
		"av1_vaapi":         "-rc_mode CQP -global_quality " + av1QIndex,
	} {
		s := &Session{Plan: Plan{VideoCodec: codec}, encoder: "h264_nvenc", Info: hevc10}
		args := strings.Join(s.videoArgs(0), " ")
		if !strings.Contains(args, want) {
			t.Errorf("%s: %s, want %q", codec, args, want)
		}
		if strings.HasPrefix(codec, "hevc_") != strings.Contains(args, "-tag:v hvc1") {
			t.Errorf("%s: Apple tag only on HEVC: %s", codec, args)
		}

		s.Plan.MaxRate = 1200000
		capped := strings.Join(s.videoArgs(0), " ")
		if !strings.Contains(capped, "-b:v 900000") || !strings.Contains(capped, "-maxrate 1200000") {
			t.Errorf("%s under a cap aims below it: %s", codec, capped)
		}
		if strings.Contains(capped, "cqp") || strings.Contains(capped, "CQP") || strings.Contains(capped, "-global_quality") {
			t.Errorf("%s under a cap keeps a fixed quality that ignores the cap: %s", codec, capped)
		}
	}

	s := &Session{Plan: Plan{VideoCodec: "av1_nvenc", MaxRate: 1200000}, encoder: "h264_nvenc", Info: hevc10}
	if args := strings.Join(s.videoArgs(0), " "); !strings.Contains(args, "-cq 34") || strings.Contains(args, "-b:v") {
		t.Errorf("NVIDIA keeps its quality target under a cap: %s", args)
	}
	intel := map[string]string{"av1": "av1_qsv", "hevc": "hevc_qsv"}
	if p := planFor(hevc10, "h264_qsv", 0, sound.Options{}, ParseCaps("av1-hw,hevc-hw").withNewer(intel)); p.VideoCodec != "hevc_qsv" {
		t.Errorf("Intel makes smaller HEVC than AV1 for the same picture, got %s", p.VideoCodec)
	}
	if p := planFor(hevc10, "h264_qsv", 0, sound.Options{}, ParseCaps("av1-hw").withNewer(intel)); p.VideoCodec != "av1_qsv" {
		t.Errorf("a device without HEVC still gets Intel's AV1, got %s", p.VideoCodec)
	}
	for format, codecs := range newerEncoders {
		for _, codec := range codecs {
			if Format(codec) != format || !usesHardware(codec) {
				t.Errorf("%s is listed as %s", codec, format)
			}
		}
	}
}

func TestVariantsArePerPlan(t *testing.T) {
	hevc := &MediaInfo{Video: &Stream{Codec: "hevc", BitDepth: 10}, Audio: []Stream{{Codec: "aac", Channels: 2}}}
	h264 := &MediaInfo{Video: &Stream{Codec: "h264", BitDepth: 8}, Audio: []Stream{{Codec: "aac", Channels: 2}}}

	if id := variantID("5-1", hevc, "", nil, Want{}); id != "5-1" {
		t.Errorf("no caps: %s", id)
	}
	if id := variantID("5-1", h264, "", ParseCaps("hevc-10,ch2"), Want{}); id != "5-1" {
		t.Errorf("an h264 file plays alike everywhere: %s", id)
	}
	a, b := variantID("5-1", hevc, "", ParseCaps("hevc-10"), Want{}), variantID("5-1", hevc, "", ParseCaps("hevc-10,opus,ch2"), Want{})
	if a == "5-1" || a != b {
		t.Errorf("same plan, same variant: %s %s", a, b)
	}
	if BaseID(a) != "5-1" || BaseID(a+"-burn2-0") != "5-1" || BaseID("-55-7-burn0-5") != "-55-7" || BaseID("5-1") != "5-1" {
		t.Errorf("BaseID: %s", BaseID(a))
	}
	keep := variantID("5-1", h264, "", ParseCaps("hevc-10,ch2"), Want{Keep: true})
	if kept := variantID("5-1", hevc, "", ParseCaps("hevc-10"), Want{Keep: true}); keep != "5-1-keep" || kept != a+"-keep" || BaseID(kept) != "5-1" {
		t.Errorf("kept copies: %s %s", keep, kept)
	}
}

func TestHDRConvertsOnlyWithAToneMap(t *testing.T) {
	hdr := &MediaInfo{Video: &Stream{Codec: "hevc", BitDepth: 10, Transfer: "smpte2084"}, Audio: []Stream{{Codec: "aac", Channels: 2}}}
	caps := ParseCaps("hevc-10")
	if p := planOf(plannable(hdr, "libplacebo"), "", 0, sound.Options{}, caps, Want{}, false, false); p.VideoCopy || !p.ToneMap {
		t.Errorf("with a tone map, to an SDR screen: %+v", p)
	}
	if p := planOf(plannable(hdr, ""), "", 0, sound.Options{}, caps, Want{}, false, false); !p.VideoCopy || p.ToneMap {
		t.Errorf("without one: %+v", p)
	}
	if !hdr.Video.HDR() {
		t.Error("planning without a tone map changed the file's own info")
	}
}

func TestHDRForcedToEncodeIsToneMapped(t *testing.T) {
	hdr := &MediaInfo{Video: &Stream{Codec: "hevc", BitDepth: 10, Transfer: "smpte2084"}, Audio: []Stream{{Codec: "aac", Channels: 2}}}
	screen := ParseCaps("hevc-10,hdr")
	if p := planOf(plannable(hdr, "libplacebo"), "", 0, sound.Options{}, screen, Want{}, false, false); !p.VideoCopy || p.ToneMap {
		t.Fatalf("an HDR screen that plays HEVC should get the copy: %+v", p)
	}
	for _, c := range []struct {
		name          string
		burned, uncut bool
		reason        string
	}{
		{"no keyframe index", false, true, "no keyframe index to cut a copied picture on"},
		{"subtitles drawn in", true, false, "subtitles drawn in"},
	} {
		p := planOf(plannable(hdr, "libplacebo"), "", 0, sound.Options{}, screen, Want{}, c.burned, c.uncut)
		if p.VideoCopy || !p.ToneMap || p.VideoCodec == "" || !strings.Contains(p.Reason, c.reason) || strings.Contains(p.Reason, "remux only") {
			t.Errorf("%s: the encoded picture must be tone mapped: %+v", c.name, p)
		}
	}
}

func TestNewerEncodersOnThisMachine(t *testing.T) {
	if os.Getenv("YORU_LIVE_ENCODERS") == "" {
		t.Skip("set YORU_LIVE_ENCODERS=1 to run every newer encoder this machine has")
	}
	ffmpeg, ffprobe := binaries(t)
	dir := t.TempDir()
	clip := filepath.Join(dir, "hevc10.mkv")
	if out, err := exec.Command(ffmpeg, "-hide_banner", "-loglevel", "error", "-y",
		"-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=24:duration=14",
		"-c:v", "libx265", "-preset", "ultrafast", "-pix_fmt", "yuv420p10le", "-x265-params", "log-level=error",
		clip).CombinedOutput(); err != nil {
		t.Skipf("no libx265 here: %v %s", err, out)
	}
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Minute)
	defer cancel()

	ran := 0
	for format, codecs := range newerEncoders {
		for _, codec := range codecs {
			if err := trialEncode(ctx, ffmpeg, codec); err != nil {
				t.Logf("%s not on this machine", codec)
				continue
			}
			ran++
			t.Run(codec, func(t *testing.T) {
				m := NewManager(ffmpeg, ffprobe, t.TempDir(), "libx264", slog.New(slog.NewTextHandler(testWriter{t}, nil)))
				base := "h264_" + codec[strings.Index(codec, "_")+1:]
				m.SetEncoder(base)
				m.SetTuning(codec, Tuning(ctx, ffmpeg, codec))
				m.SetNewer(map[string]string{format: codec})
				for _, want := range []Want{{}, {Height: 480, Rate: 1_200_000}} {
					s, err := m.OpenFor(ctx, "7-1", clip, clip, ParseCaps(format+"-hw"), want)
					if err != nil {
						t.Fatal(err)
					}
					if s.Plan.VideoCodec != codec {
						t.Fatalf("plan %s, want %s", s.Plan.VideoCodec, codec)
					}
					if err := s.WaitSegment(ctx, 1, 2*time.Minute); err != nil {
						t.Fatal(err)
					}
					init, _ := os.ReadFile(s.InitPath())
					seg, _ := os.ReadFile(s.SegmentPath(1))
					joined := filepath.Join(t.TempDir(), "joined.mp4")
					if err := os.WriteFile(joined, append(init, seg...), 0o644); err != nil {
						t.Fatal(err)
					}
					out, err := exec.Command(ffprobe, "-v", "error", "-select_streams", "v", "-count_frames",
						"-show_entries", "stream=codec_name,codec_tag_string,pix_fmt,height,nb_read_frames", "-of", "csv=p=0",
						joined).CombinedOutput()
					t.Logf("%+v: %s", want, strings.TrimSpace(string(out)))
					if err != nil || !strings.HasPrefix(string(out), format+",") || !strings.Contains(string(out), "yuv420p") {
						t.Errorf("segment 1 with %+v: %s %v", want, out, err)
					}
					m.Close(s.ID)
				}
			})
		}
	}
	if ran == 0 {
		t.Skip("no newer encoder works on this machine")
	}
}

func TestEncoderOptions(t *testing.T) {
	tuned := map[string][]string{"h264_nvenc": {"-spatial-aq", "1"}}
	args := func(codec string) string {
		s := &Session{Plan: Plan{VideoCodec: codec}, encoder: codec, tuned: tuned}
		return strings.Join(s.videoArgs(0), " ")
	}
	if got := args("h264_nvenc"); !strings.Contains(got, "-spatial-aq 1") {
		t.Errorf("nvenc: %s", got)
	}
	if got := args("libx264"); strings.Contains(got, "spatial-aq") || !strings.Contains(got, "-tune animation") {
		t.Errorf("libx264: %s", got)
	}
	s := &Session{Info: &MediaInfo{Video: &Stream{Codec: "hevc"}}, Plan: Plan{VideoCopy: true}}
	if got := s.videoArgs(0); !slices.Equal(got, []string{"-c:v", "copy", "-tag:v", "hvc1"}) {
		t.Errorf("hevc copy: %v", got)
	}
}

func TestDeviceVariantSession(t *testing.T) {
	ffmpeg, ffprobe := binaries(t)
	dir := t.TempDir()
	clip := filepath.Join(dir, "hevc.mkv")
	if out, err := exec.Command(ffmpeg, "-hide_banner", "-loglevel", "error", "-y",
		"-f", "lavfi", "-i", "testsrc2=size=640x360:rate=24:duration=8",
		"-f", "lavfi", "-i", "sine=frequency=440:duration=8",
		"-c:v", "libx265", "-preset", "ultrafast", "-pix_fmt", "yuv420p10le", "-x265-params", "log-level=error",
		"-c:a", "ac3", "-ac", "6", clip).CombinedOutput(); err != nil {
		t.Skipf("no libx265 here: %v %s", err, out)
	}

	m := NewManager(ffmpeg, ffprobe, t.TempDir(), "libx264", slog.New(slog.NewTextHandler(testWriter{t}, nil)))
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Minute)
	defer cancel()

	anyBrowser, err := m.OpenFor(ctx, "9-1", clip, clip, nil, Want{})
	if err != nil {
		t.Fatal(err)
	}
	device, err := m.OpenFor(ctx, "9-1", clip, clip, ParseCaps("hevc-10,ch2"), Want{})
	if err != nil {
		t.Fatal(err)
	}
	defer m.Close(anyBrowser.ID)
	defer m.Close(device.ID)

	if anyBrowser.ID != "9-1" || anyBrowser.Plan.VideoCopy {
		t.Errorf("any browser: %s %+v", anyBrowser.ID, anyBrowser.Plan)
	}
	if device.ID == "9-1" || !device.Plan.VideoCopy || !device.Plan.ForDevice || device.Info != anyBrowser.Info {
		t.Errorf("device: %s %+v, own probe %v", device.ID, device.Plan, device.Info != anyBrowser.Info)
	}
	if again, _ := m.OpenFor(ctx, "9-1", clip, clip, ParseCaps("hevc-10"), Want{}); again != device {
		t.Error("the same plan opened another session")
	} else {
		m.Close(again.ID)
	}
	if s, ok := m.Episode("9-1"); !ok || BaseID(s.ID) != "9-1" {
		t.Error("the episode's sessions aren't found by its id")
	}

	if err := device.WaitSegment(ctx, 0, time.Minute); err != nil {
		t.Fatal(err)
	}
	init, err := os.ReadFile(device.InitPath())
	if err != nil || !bytes.Contains(init, []byte("hvc1")) {
		t.Errorf("init is not tagged hvc1 (%v)", err)
	}
	seg, _ := os.ReadFile(device.SegmentPath(0))
	joined := filepath.Join(dir, "joined.mp4")
	if err := os.WriteFile(joined, append(init, seg...), 0o644); err != nil {
		t.Fatal(err)
	}
	out, err := exec.Command(ffprobe, "-v", "error", "-show_entries", "stream=codec_name,channels", "-of", "csv=p=0",
		joined).CombinedOutput()
	if err != nil || !strings.Contains(string(out), "hevc") || !strings.Contains(string(out), "aac,2") {
		t.Errorf("segment 0: %s %v, want hevc copied and stereo AAC", out, err)
	}
}
