package transcode

import (
	"bytes"
	"cmp"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"maps"
	"math"
	"os/exec"
	"slices"
	"strconv"
	"strings"
	"time"
	"yoru/internal/proc"
	"yoru/internal/sound"
)

type Stream struct {
	Index      int     `json:"index"`
	Kind       string  `json:"kind"`
	Codec      string  `json:"codec"`
	Profile    string  `json:"profile"`
	BitDepth   int     `json:"bitDepth"`
	Width      int     `json:"width"`
	Height     int     `json:"height"`
	Channels   int     `json:"channels"`
	Language   string  `json:"language"`
	Title      string  `json:"title"`
	Default    bool    `json:"default"`
	Forced     bool    `json:"forced"`
	Transfer   string  `json:"transfer,omitempty"`
	FieldOrder string  `json:"fieldOrder,omitempty"`
	DVProfile  int     `json:"dvProfile,omitempty"`
	FPS        float64 `json:"fps,omitempty"`
	PixelShape float64 `json:"-"`
	WrittenFPS float64 `json:"-"`
	UnevenRate bool    `json:"-"`
	FullColour bool    `json:"-"`
}

func (s Stream) Aspect() float64 {
	if s.Width <= 0 || s.Height <= 0 {
		return 0
	}
	shape := s.PixelShape
	if shape <= 0 {
		shape = 1
	}
	return shape * float64(s.Width) / float64(s.Height)
}

func pixelShape(ratio string) float64 {
	num, den, _ := strings.Cut(ratio, ":")
	n, errN := strconv.ParseFloat(num, 64)
	d, errD := strconv.ParseFloat(den, 64)
	if errN != nil || errD != nil || !(n > 0) || !(d > 0) {
		return 1
	}
	return n / d
}

func writtenRate(base, avg string, interlaced bool) float64 {
	b, a := frameRate(base), frameRate(avg)
	if b == 0 || b > 210 && a > 0 && a < 70 || interlaced && a > 0 && a < 0.7*b {
		return a
	}
	return b
}

func frameRate(rates ...string) float64 {
	for _, rate := range rates {
		num, den, ok := strings.Cut(rate, "/")
		n, errN := strconv.ParseFloat(num, 64)
		d, errD := strconv.ParseFloat(den, 64)
		if !ok || errN != nil || errD != nil || n <= 0 || d <= 0 {
			continue
		}
		if fps := n / d; fps < 1000 {
			return math.Round(fps*1000) / 1000
		}
	}
	return 0
}

func unevenRate(written, seconds float64, tags map[string]string) bool {
	for k, v := range tags {
		if strings.HasPrefix(strings.ToUpper(k), "NUMBER_OF_FRAMES") {
			frames, err := strconv.ParseFloat(v, 64)
			even := written * seconds
			return err == nil && frames > 0 && even > 0 && math.Abs(frames-even) > 0.005*even+1
		}
	}
	return false
}

func (s Stream) HDR() bool { return s.HDRCurve() || s.DVProfile > 0 }

func (s Stream) HDRCurve() bool { return s.Transfer == "smpte2084" || s.Transfer == "arib-std-b67" }

func (s Stream) Interlaced() bool {
	switch s.FieldOrder {
	case "tt", "bb", "tb", "bt":
		return true
	}
	return false
}

type Attachment struct {
	Index    int    `json:"index"`
	Filename string `json:"filename"`
	MimeType string `json:"mimeType"`
}

type Chapter struct {
	Title string  `json:"title"`
	Start float64 `json:"start"`
	End   float64 `json:"end"`
	Kind  string  `json:"kind"`
}

func songKind(title string) string {
	t := strings.ToLower(strings.TrimSpace(title))
	var head string
	if fields := strings.FieldsFunc(t, func(r rune) bool {
		return r == ' ' || r == '-' || r == '_'
	}); len(fields) > 0 {
		head = strings.TrimRight(fields[0], "0123456789")
	}
	switch {
	case head == "op", strings.Contains(t, "opening"):
		return "op"
	case head == "ed", strings.Contains(t, "ending"):
		return "ed"
	}
	return ""
}

func dropLinked(chapters []Chapter) {
	for i, c := range chapters {
		if (c.Kind == "op" || c.Kind == "ed") && slices.ContainsFunc(chapters, func(o Chapter) bool {
			return o.Start == c.Start && chapterKind(o.Title) != c.Kind
		}) {
			chapters[i].Kind = ""
		}
	}
}

func dropLookalikes(chapters []Chapter) {
	for _, kind := range []string{"op", "ed"} {
		if !slices.ContainsFunc(chapters, func(c Chapter) bool { return c.Kind == kind && songKind(c.Title) == kind }) {
			continue
		}
		for i, c := range chapters {
			if c.Kind == kind && songKind(c.Title) != kind {
				chapters[i].Kind = ""
			}
		}
	}
}

func chapterKind(title string) string {
	t := strings.ToLower(strings.TrimSpace(title))
	song := songKind(title)
	switch {
	case song == "op", strings.Contains(t, "intro"):
		return "op"
	case song == "ed", strings.Contains(t, "credits"), strings.Contains(t, "outro"):
		return "ed"
	case containsAny(t, "recap", "previously", "前回"):
		return "recap"
	case containsAny(t, "preview", "next episode", "next ep", "next time", "yokoku", "予告"):
		return "preview"
	case containsAny(t, "eyecatch", "eye catch", "eye-catch", "アイキャッチ"):
		return "eyecatch"
	}
	return ""
}

func KnownChapters(chapters []Chapter) []Chapter {
	var known []Chapter
	for _, c := range chapters {
		if c.End <= c.Start {
			continue
		}
		c.Kind = chapterKind(c.Title)
		if lo, hi := plausibleSpan(c.Kind); c.End-c.Start < lo || c.End-c.Start > hi {
			c.Kind = ""
		}
		known = append(known, c)
	}
	dropLinked(known)
	dropLookalikes(known)
	return known
}

func plausibleSpan(kind string) (lo, hi float64) {
	switch kind {
	case "eyecatch":
		return 1, 30
	case "preview":
		return 5, 120
	case "recap":
		return 10, 300
	default:
		return 15, 240
	}
}

func containsAny(s string, words ...string) bool {
	for _, w := range words {
		if strings.Contains(s, w) {
			return true
		}
	}
	return false
}

type MediaInfo struct {
	Duration    float64      `json:"duration"`
	Container   string       `json:"container"`
	Bitrate     int64        `json:"bitrate"`
	Video       *Stream      `json:"video"`
	Audio       []Stream     `json:"audio"`
	Subtitles   []Stream     `json:"subtitles"`
	Attachments []Attachment `json:"attachments"`
	Chapters    []Chapter    `json:"chapters"`
}

type ffprobeOutput struct {
	Format struct {
		Duration   string `json:"duration"`
		BitRate    string `json:"bit_rate"`
		FormatName string `json:"format_name"`
	} `json:"format"`
	Streams []struct {
		Index      int    `json:"index"`
		CodecName  string `json:"codec_name"`
		CodecType  string `json:"codec_type"`
		Profile    string `json:"profile"`
		Width      int    `json:"width"`
		Height     int    `json:"height"`
		Channels   int    `json:"channels"`
		PixFmt     string `json:"pix_fmt"`
		BitsPerRaw string `json:"bits_per_raw_sample"`
		Transfer   string `json:"color_transfer"`
		FieldOrder string `json:"field_order"`
		AvgRate    string `json:"avg_frame_rate"`
		BaseRate   string `json:"r_frame_rate"`
		PixelShape string `json:"sample_aspect_ratio"`
		SideData   []struct {
			Type      string `json:"side_data_type"`
			DVProfile int    `json:"dv_profile"`
		} `json:"side_data_list"`
		Duration    string `json:"duration"`
		Disposition struct {
			Default  int `json:"default"`
			Forced   int `json:"forced"`
			Attached int `json:"attached_pic"`
		} `json:"disposition"`
		Tags map[string]string `json:"tags"`
	} `json:"streams"`
	Chapters []struct {
		StartTime string            `json:"start_time"`
		EndTime   string            `json:"end_time"`
		Tags      map[string]string `json:"tags"`
	} `json:"chapters"`
}

func firstLine(s string) string {
	if i := strings.IndexAny(s, "\r\n"); i >= 0 {
		return strings.TrimSpace(s[:i])
	}
	return s
}

type Prober struct {
	ffprobe *tool
}

func NewProber(ffprobe string) *Prober { return &Prober{ffprobe: newTool(ffprobe)} }

var probeLimit = 3 * time.Minute

var (
	ErrProbeTimeout = errors.New("the start of the file didn't arrive")
	ErrUnreadable   = errors.New("the file can't be read as a video")
	ErrNoLength     = errors.New("the file doesn't say how long it is")
)

const longestVideo = 100 * 3600.0

func (p *Prober) Probe(ctx context.Context, url string) (*MediaInfo, error) {
	ctx, cancel := context.WithTimeout(ctx, probeLimit)
	defer cancel()

	cmd := proc.Hide(exec.CommandContext(ctx, p.ffprobe.path(), append([]string{
		"-v", "error",
		"-print_format", "json",
		"-show_format",
		"-show_streams",
		"-show_chapters",
		"-analyzeduration", "2M",
		"-probesize", "8M",
	}, Input(url)...)...))

	var stderr bytes.Buffer
	cmd.Stderr = &stderr

	out, err := cmd.Output()
	if err != nil && ctx.Err() != nil {
		return nil, fmt.Errorf("ffprobe: %w within %s", ErrProbeTimeout, probeLimit)
	}
	reason := strings.TrimSpace(stderr.String())
	if err != nil && strings.Contains(reason, "not on whitelist") || startsAsText(ctx, url) {
		return nil, fmt.Errorf("ffprobe: %w: %s", ErrNotVideo, firstLine(reason))
	}
	if err != nil {
		if strings.Contains(reason, "Invalid data found") {
			err = fmt.Errorf("%w: %w", ErrUnreadable, err)
		}
		if reason != "" {
			return nil, fmt.Errorf("ffprobe: %w: %s", err, firstLine(reason))
		}
		return nil, fmt.Errorf("ffprobe: %w", err)
	}

	var raw ffprobeOutput
	if err := json.Unmarshal(out, &raw); err != nil {
		return nil, fmt.Errorf("ffprobe output: %w", err)
	}

	info := &MediaInfo{Container: raw.Format.FormatName}
	info.Duration, _ = strconv.ParseFloat(raw.Format.Duration, 64)
	info.Bitrate, _ = strconv.ParseInt(raw.Format.BitRate, 10, 64)

	var mediaEnd float64
	lengthsKnown, pictures := true, 0
	media := func(duration string, tags map[string]string) {
		n := streamSeconds(duration, tags)
		lengthsKnown = lengthsKnown && n > 0
		mediaEnd = max(mediaEnd, n)
	}
	for _, s := range raw.Streams {
		stream := Stream{
			Index:    s.Index,
			Kind:     s.CodecType,
			Codec:    s.CodecName,
			Profile:  s.Profile,
			Width:    s.Width,
			Height:   s.Height,
			Channels: s.Channels,
			Language: s.Tags["language"],
			Title:    s.Tags["title"],
			Default:  s.Disposition.Default == 1,
			Forced:   s.Disposition.Forced == 1,
			BitDepth: bitDepth(s.PixFmt, s.BitsPerRaw),
		}
		if s.CodecType == "video" {
			stream.Transfer, stream.FieldOrder = s.Transfer, s.FieldOrder
			stream.FPS = frameRate(s.AvgRate, s.BaseRate)
			stream.WrittenFPS = writtenRate(s.BaseRate, s.AvgRate, stream.Interlaced())
			stream.UnevenRate = !stream.Interlaced() && unevenRate(stream.WrittenFPS, streamSeconds(s.Duration, s.Tags), s.Tags)
			stream.FullColour = containsAny(s.PixFmt, "422", "440", "444")
			stream.PixelShape = pixelShape(s.PixelShape)
			for _, d := range s.SideData {
				if d.DVProfile > 0 {
					stream.DVProfile = d.DVProfile
				}
			}
		}

		switch s.CodecType {
		case "video":
			if s.Disposition.Attached == 1 {
				continue
			}
			if pictures++; info.Video == nil {
				info.Video = &stream
			}
			media(s.Duration, s.Tags)
		case "audio":
			info.Audio = append(info.Audio, stream)
			media(s.Duration, s.Tags)
		case "subtitle":
			info.Subtitles = append(info.Subtitles, stream)
		case "attachment":
			info.Attachments = append(info.Attachments, Attachment{
				Index:    s.Index,
				Filename: s.Tags["filename"],
				MimeType: s.Tags["mimetype"],
			})
		}
	}

	for _, c := range raw.Chapters {
		start, _ := strconv.ParseFloat(c.StartTime, 64)
		end, _ := strconv.ParseFloat(c.EndTime, 64)
		info.Chapters = append(info.Chapters, Chapter{Title: c.Tags["title"], Start: start, End: end})
	}
	info.Chapters = KnownChapters(info.Chapters)

	if info.Video == nil {
		return nil, fmt.Errorf("%w: no picture in %s", ErrNotVideo, url)
	}
	if lengthsKnown && mediaEnd > 0 && mediaEnd < info.Duration && info.Duration-mediaEnd <= maxSubtitleOverhang {
		info.Duration = mediaEnd
	}
	if info.Duration <= 0 {
		info.Duration = mediaEnd
	}
	if !(info.Duration <= longestVideo) {
		if !(mediaEnd > 0 && mediaEnd <= longestVideo) {
			return nil, fmt.Errorf("%w: it claims to run %.0f hours", ErrUnreadable, info.Duration/3600)
		}
		info.Duration = mediaEnd
	}
	if pictures > 1 {
		info.Audio = dropMirror(info.Audio)
		info.Subtitles = dropMirror(info.Subtitles)
	}
	return info, nil
}

const maxSubtitleOverhang = 30.0

func streamSeconds(duration string, tags map[string]string) float64 {
	if v, err := strconv.ParseFloat(duration, 64); err == nil && v > 0 {
		return v
	}
	for _, k := range slices.Sorted(maps.Keys(tags)) {
		var h, m int
		var s float64
		if strings.HasPrefix(strings.ToUpper(k), "DURATION") {
			if n, _ := fmt.Sscanf(tags[k], "%d:%d:%f", &h, &m, &s); n == 3 {
				return float64(h*3600+m*60) + s
			}
		}
	}
	return 0
}

func dropMirror(tracks []Stream) []Stream {
	n := len(tracks)
	if n < 2 || n%2 != 0 {
		return tracks
	}
	half := n / 2
	for i := range half {
		a, b := tracks[i], tracks[half+i]
		if b.Index <= a.Index || a.Kind != b.Kind || a.Codec != b.Codec || a.Language != b.Language ||
			a.Title != b.Title || a.Channels != b.Channels || a.Default != b.Default || a.Forced != b.Forced {
			return tracks
		}
	}
	return tracks[:half]
}

func bitDepth(pixFmt, bitsPerRaw string) int {
	if n, err := strconv.Atoi(bitsPerRaw); err == nil && n > 0 {
		return n
	}
	switch {
	case strings.Contains(pixFmt, "p10"):
		return 10
	case strings.Contains(pixFmt, "p12"):
		return 12
	case pixFmt != "":
		return 8
	}
	return 0
}

type Plan struct {
	VideoCopy   bool          `json:"videoCopy"`
	AudioCopy   bool          `json:"audioCopy"`
	VideoCodec  string        `json:"videoCodec"`
	AudioCodec  string        `json:"audioCodec"`
	Channels    int           `json:"channels,omitempty"`
	ForDevice   bool          `json:"forDevice,omitempty"`
	ToneMap     bool          `json:"toneMap,omitempty"`
	Deinterlace bool          `json:"deinterlace,omitempty"`
	Soften      bool          `json:"soften,omitempty"`
	Height      int           `json:"height,omitempty"`
	MaxRate     int           `json:"maxRate,omitempty"`
	Sound       sound.Options `json:"sound"`
	Reason      string        `json:"reason"`
}

func PlanFor(info *MediaInfo, encoder string) Plan {
	return planFor(info, encoder, 0, sound.Options{}, nil)
}

func planOf(info *MediaInfo, encoder string, track int, snd sound.Options, caps *Caps, want Want, burned, uncut bool) Plan {
	plan := planWith(info, encoder, track, snd, caps, want)
	why := ""
	switch {
	case burned:
		why = "subtitles drawn in"
	case uncut && plan.VideoCopy:
		why = "no keyframe index to cut a copied picture on"
	default:
		return plan
	}
	if info.Video == nil {
		return plan
	}
	forced := want
	forced.encode = true
	plan = planWith(info, encoder, track, snd, caps, forced)
	plan.Reason = strings.TrimPrefix(strings.TrimPrefix(plan.Reason, "remux only")+"; "+why, "; ")
	return plan
}

func plannable(info *MediaInfo, toneMapper string) *MediaInfo {
	if toneMapper != "" || info.Video == nil || !info.Video.HDR() {
		return info
	}
	shown, v := *info, *info.Video
	v.Transfer, v.DVProfile = "", 0
	shown.Video = &v
	return &shown
}

func planFor(info *MediaInfo, encoder string, track int, snd sound.Options, caps *Caps) Plan {
	return planWith(info, encoder, track, snd, caps, Want{})
}

func planWith(info *MediaInfo, encoder string, track int, snd sound.Options, caps *Caps, want Want) Plan {
	plan := Plan{VideoCopy: true, AudioCopy: true, Sound: sound.Normalized(snd)}
	var reasons []string

	switch v := info.Video; {
	case v == nil:
	case v.Codec == "h264" && v.BitDepth <= 8 && v.FullColour:
		plan.VideoCopy = caps.Decodes("h264-444", 0)
	case caps != nil:
		plan.VideoCopy = caps.Decodes(v.Codec, v.BitDepth)
	case v.Codec == "h264" && v.BitDepth <= 8:
	case v.Codec == "vp9", v.Codec == "av1":
	default:
		plan.VideoCopy = false
	}
	if !plan.VideoCopy {
		reasons = append(reasons, fmt.Sprintf("video %s %d-bit", info.Video.Codec, info.Video.BitDepth))
	}
	if v := info.Video; v != nil {
		plan.Deinterlace = v.Interlaced()
		plan.Soften = want.Soften
		if want.Height > 0 && (v.Height > want.Height || info.Bitrate > int64(want.Rate)*5/4) {
			plan.Height, plan.MaxRate = min(v.Height, want.Height), want.Rate
		}
		encoded := want.encode || !plan.VideoCopy || plan.Deinterlace || plan.Soften || plan.MaxRate > 0
		plan.ToneMap = v.HDR() && (encoded || caps == nil || !caps.HDR) || v.DVProfile == 5
		if want.encode {
			plan.VideoCopy = false
		}
		for _, change := range []struct {
			on   bool
			what string
		}{
			{plan.ToneMap, "HDR for this screen"}, {plan.Deinterlace, "interlacing"}, {plan.Soften, "softened flashing"},
			{plan.MaxRate > 0, fmt.Sprintf("a %dp cap", plan.Height)},
		} {
			if change.on {
				plan.VideoCopy = false
				reasons = append(reasons, change.what)
			}
		}
	}
	if !plan.VideoCopy {
		plan.VideoCodec = cmp.Or(encoder, softwareEncoder)
		if caps != nil && caps.encoder != "" && usesHardware(encoder) {
			plan.VideoCodec = caps.encoder
		}
	}

	if track < 0 || track >= len(info.Audio) {
		track = 0
	}
	if len(info.Audio) > 0 {
		a := info.Audio[track]
		if caps != nil {
			plan.AudioCopy = caps.Decodes(a.Codec, 0)
		} else {
			switch a.Codec {
			case "aac", "opus", "flac":
			default:
				plan.AudioCopy = false
			}
		}
		if want.Rate > 0 && (a.Codec == "flac" || lossless(a) || a.Channels > 2 && want.Rate <= Steps["480"][1]) {
			plan.AudioCopy = false
		}
		if !plan.AudioCopy {
			reasons = append(reasons, "audio "+a.Codec)
		}
		if plan.Sound.Any() {
			plan.AudioCopy = false
			reasons = append(reasons, "sound")
		}
		if !plan.AudioCopy {
			plan.AudioCodec = "aac"
			if lossless(a) && want.Rate == 0 && (caps == nil || caps.Decodes("flac", 0)) {
				plan.AudioCodec = "flac"
			}
			plan.Channels = channelsOut(a, plan.AudioCodec, plan.Sound.Any() || want.Rate > 0, caps)
		}
	}

	if len(reasons) > 0 {
		plan.Reason = "re-encoding " + strings.Join(reasons, " and ")
	} else {
		plan.Reason = "remux only"
	}
	if caps != nil {
		anyBrowser := planFor(info, encoder, track, snd, nil)
		plan.ForDevice = plan.VideoCopy && !anyBrowser.VideoCopy || plan.AudioCopy && !anyBrowser.AudioCopy ||
			!plan.VideoCopy && Format(plan.VideoCodec) != Format(anyBrowser.VideoCodec)
	}
	return plan
}

func channelsOut(a Stream, codec string, shaped bool, caps *Caps) int {
	switch {
	case shaped:
		return 2
	case caps != nil && caps.Channels >= 6 && a.Channels > 2:
		return 6
	case codec == "flac" && (caps == nil || caps.Channels == 0):
		return 0
	}
	return 2
}

func lossless(a Stream) bool {
	switch a.Codec {
	case "truehd", "mlp", "alac", "wavpack", "tta", "ape":
		return true
	case "dts":
		return strings.Contains(strings.ToUpper(a.Profile), "HD MA")
	}
	return strings.HasPrefix(a.Codec, "pcm_")
}
