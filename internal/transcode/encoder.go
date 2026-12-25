package transcode

import (
	"context"
	"fmt"
	"log/slog"
	"os/exec"
	"runtime"
	"strings"
	"time"

	"yoru/internal/proc"
)

var hardwareEncoders = map[string][]string{
	"windows": {"h264_nvenc", "h264_qsv", "h264_amf"},
	"darwin":  {"h264_videotoolbox"},
	"linux":   {"h264_nvenc", "h264_qsv", "h264_vaapi"},
}[runtime.GOOS]

var newerEncoders = map[string]map[string][]string{
	"windows": {"av1": {"av1_nvenc", "av1_qsv", "av1_amf"}, "hevc": {"hevc_nvenc", "hevc_qsv", "hevc_amf"}},
	"darwin":  {"hevc": {"hevc_videotoolbox"}},
	"linux":   {"av1": {"av1_nvenc", "av1_qsv", "av1_vaapi"}, "hevc": {"hevc_nvenc", "hevc_qsv", "hevc_vaapi"}},
}[runtime.GOOS]

var newerOrder = []string{"av1", "hevc"}

const (
	qsvHEVCQuality = "17"
	qsvAV1Quality  = "18"
	hevcQP         = "17"
	av1QIndex      = "24"
)

func preferred(newer map[string]string) []string {
	if strings.HasSuffix(newer["av1"], "_qsv") {
		return []string{"hevc", "av1"}
	}
	return newerOrder
}

const vaapiDevice = "/dev/dri/renderD128"

func DetectNewer(ctx context.Context, ffmpeg string, log *slog.Logger) map[string]string {
	out, err := proc.Hide(exec.CommandContext(ctx, ffmpeg, "-hide_banner", "-encoders")).Output()
	if err != nil {
		return nil
	}
	available := string(out)
	found := map[string]string{}
	for _, format := range newerOrder {
		for _, codec := range newerEncoders[format] {
			if !strings.Contains(available, codec) {
				continue
			}
			if err := trialEncode(ctx, ffmpeg, codec); err != nil {
				log.Debug("newer encoder unusable here", "encoder", codec, "err", err)
				continue
			}
			found[format] = codec
			break
		}
	}
	return found
}

func IsHardwareEncoder(codec string) bool { return usesHardware(codec) }

func DetectEncoder(ctx context.Context, ffmpeg string, log *slog.Logger) string {
	out, err := proc.Hide(exec.CommandContext(ctx, ffmpeg, "-hide_banner", "-encoders")).Output()
	if err != nil {
		return softwareEncoder
	}
	available := string(out)

	for _, codec := range hardwareEncoders {
		if !strings.Contains(available, codec) {
			continue
		}
		if err := trialEncode(ctx, ffmpeg, codec); err != nil {
			log.Info("hardware encoder unusable here", "encoder", codec, "err", err)
			continue
		}
		return codec
	}
	return softwareEncoder
}

func CanEncode(ctx context.Context, ffmpeg string) bool {
	out, err := proc.Hide(exec.CommandContext(ctx, ffmpeg, "-hide_banner", "-encoders")).Output()
	if err != nil {
		return false
	}
	available := string(out)
	if strings.Contains(available, " "+softwareEncoder+" ") {
		return true
	}
	for _, codec := range hardwareEncoders {
		if strings.Contains(available, codec) && trialEncode(ctx, ffmpeg, codec) == nil {
			return true
		}
	}
	return false
}

func Version(ctx context.Context, binary string) string {
	out, err := proc.Hide(exec.CommandContext(ctx, binary, "-hide_banner", "-version")).Output()
	if err != nil {
		return ""
	}
	fields := strings.Fields(string(out))
	if len(fields) >= 3 && fields[1] == "version" {
		return fields[2]
	}
	return ""
}

var tunings = map[string][][]string{
	"h264_nvenc": {
		{"-spatial-aq", "1", "-temporal-aq", "1", "-rc-lookahead", "20", "-no-scenecut", "1"},
		{"-spatial-aq", "1", "-rc-lookahead", "20", "-no-scenecut", "1"},
	},
	"hevc_nvenc": {
		{"-spatial-aq", "1", "-temporal-aq", "1", "-rc-lookahead", "20", "-no-scenecut", "1"},
		{"-spatial-aq", "1", "-rc-lookahead", "20", "-no-scenecut", "1"},
	},
	"av1_nvenc": {
		{"-spatial-aq", "1", "-temporal-aq", "1", "-rc-lookahead", "20", "-no-scenecut", "1"},
		{"-spatial-aq", "1", "-rc-lookahead", "20", "-no-scenecut", "1"},
	},
	"h264_qsv":          {{"-look_ahead", "1", "-look_ahead_depth", "20", "-adaptive_i", "0"}},
	"h264_videotoolbox": {{"-q:v", "65"}},
	"hevc_videotoolbox": {{"-q:v", "65"}},
}

func Tuning(ctx context.Context, ffmpeg, codec string) []string {
	for _, set := range tunings[codec] {
		if trialEncode(ctx, ffmpeg, codec, set...) == nil {
			return set
		}
	}
	return nil
}

func ToneMapper(ctx context.Context, ffmpeg string) string {
	for _, name := range []string{"libplacebo", "zscale"} {
		if canToneMap(ctx, ffmpeg, name) {
			return name
		}
	}
	return ""
}

func canToneMap(ctx context.Context, ffmpeg, name string) bool {
	ctx, cancel := context.WithTimeout(ctx, 30*time.Second)
	defer cancel()
	return proc.Hide(exec.CommandContext(ctx, ffmpeg, "-hide_banner", "-loglevel", "error", "-nostdin",
		"-f", "lavfi", "-i", "testsrc2=size=320x180:rate=24,format=yuv420p10le,"+
			"setparams=color_trc=smpte2084:color_primaries=bt2020:colorspace=bt2020nc",
		"-frames:v", "12", "-vf", toneMaps[name], "-f", "null", "-")).Run() == nil
}

func trialEncode(ctx context.Context, ffmpeg, codec string, tuning ...string) error {
	ctx, cancel := context.WithTimeout(ctx, 30*time.Second)
	defer cancel()

	s := &Session{Plan: Plan{VideoCodec: codec}, encoder: codec, tuned: map[string][]string{codec: tuning}}
	args := []string{"-hide_banner", "-loglevel", "error", "-nostdin"}
	args = append(args, s.deviceArgs()...)
	args = append(args,
		"-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=24,format=yuv420p10le",
		"-frames:v", "24",
	)
	args = append(args, s.videoArgs(0)...)
	args = append(args, "-f", "null", "-")

	out, err := proc.Hide(exec.CommandContext(ctx, ffmpeg, args...)).CombinedOutput()
	if err != nil {
		return fmt.Errorf("%w: %s", err, lastLines(string(out), 3))
	}
	return nil
}
