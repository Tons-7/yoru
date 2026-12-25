package server

import (
	"cmp"
	"fmt"
	"math"
	"net/http"
	"strconv"
	"strings"

	"yoru/internal/transcode"
)

func airplayMaster(session *transcode.Session, choice string) string {
	var b strings.Builder
	b.WriteString("#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-INDEPENDENT-SEGMENTS\n")
	texts := textTracks(session)
	chosen := -1
	for i, sub := range texts {
		if choice == strconv.Itoa(sub.Index) || choice == "" && sub.Default && chosen < 0 {
			chosen = i
		}
	}
	clean := strings.NewReplacer(`"`, "'", "\n", " ", "\r", " ")
	used := map[string]bool{}
	for i, sub := range texts {
		def, auto := "NO", "YES"
		if i == chosen {
			def = "YES"
		} else if choice != "" {
			auto = "NO"
		}
		name := clean.Replace(cmp.Or(sub.Title, sub.Language, "Subtitles "+strconv.Itoa(i+1)))
		for first, n := name, 2; used[name]; n++ {
			name = first + " " + strconv.Itoa(n)
		}
		used[name] = true
		lang := ""
		if sub.Language != "" {
			lang = `,LANGUAGE="` + clean.Replace(sub.Language) + `"`
		}
		fmt.Fprintf(&b, `#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID="subs",NAME="%s"%s,DEFAULT=%s,AUTOSELECT=%s,URI="subs-%d.m3u8"`+"\n",
			name, lang, def, auto, sub.Index)
	}
	group := ""
	if len(texts) > 0 {
		group = `,SUBTITLES="subs"`
	}
	rate := session.Info.Bitrate
	if rate <= 0 {
		rate = 8_000_000
	}
	fmt.Fprintf(&b, "#EXT-X-STREAM-INF:BANDWIDTH=%d%s\nplaylist.m3u8\n", rate, group)
	return b.String()
}

const airplayPiece = 60.0

func airplaySubtitles(session *transcode.Session, track int) string {
	d := session.Info.Duration
	var b strings.Builder
	fmt.Fprintf(&b, "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:%d\n#EXT-X-MEDIA-SEQUENCE:0\n#EXT-X-PLAYLIST-TYPE:VOD\n",
		int(airplayPiece))
	for i := range max(1, int(math.Ceil(d/airplayPiece))) {
		fmt.Fprintf(&b, "#EXTINF:%.3f,\nsubs-%d-%d.vtt\n", max(0, min(airplayPiece, d-float64(i)*airplayPiece)), track, i)
	}
	b.WriteString("#EXT-X-ENDLIST\n")
	return b.String()
}

func airplayCues(vtt []byte, piece int) []byte {
	from, to := float64(piece)*airplayPiece, float64(piece+1)*airplayPiece
	blocks := strings.Split(strings.ReplaceAll(string(vtt), "\r\n", "\n"), "\n\n")
	var b strings.Builder
	head, _, _ := strings.Cut(blocks[0], "\n")
	b.WriteString(head)
	b.WriteString("\nX-TIMESTAMP-MAP=MPEGTS:0,LOCAL:00:00:00.000\n")
	for _, block := range blocks[1:] {
		start, end, ok := cueTimes(block)
		if ok && start < to && end > from {
			b.WriteString("\n")
			b.WriteString(strings.Trim(block, "\n"))
			b.WriteString("\n")
		}
	}
	return []byte(b.String())
}

func cueDelay(r *http.Request) float64 {
	delay, _ := strconv.ParseFloat(r.URL.Query().Get("delay"), 64)
	if math.IsNaN(delay) || math.IsInf(delay, 0) {
		return 0
	}
	return delay
}

func delayQuery(delay float64) string {
	if delay == 0 {
		return ""
	}
	return "?delay=" + strconv.FormatFloat(delay, 'f', -1, 64)
}

func delayCues(vtt []byte, delay float64) []byte {
	blocks := strings.Split(strings.ReplaceAll(string(vtt), "\r\n", "\n"), "\n\n")
	kept := blocks[:0]
	for _, block := range blocks {
		start, end, ok := cueTimes(block)
		if !ok {
			kept = append(kept, block)
			continue
		}
		if end+delay <= 0 {
			continue
		}
		lines := strings.Split(block, "\n")
		for i, line := range lines {
			if _, right, found := strings.Cut(line, "-->"); found {
				_, settings, _ := strings.Cut(strings.TrimSpace(right), " ")
				lines[i] = strings.TrimRight(vttClock(max(0, start+delay))+" --> "+vttClock(end+delay)+" "+settings, " ")
				break
			}
		}
		kept = append(kept, strings.Join(lines, "\n"))
	}
	return []byte(strings.Join(kept, "\n\n"))
}

func vttClock(seconds float64) string {
	ms := int64(math.Round(seconds * 1000))
	return fmt.Sprintf("%02d:%02d:%02d.%03d", ms/3_600_000, ms/60_000%60, ms/1000%60, ms%1000)
}

func cueTimes(block string) (start, end float64, ok bool) {
	for line := range strings.SplitSeq(block, "\n") {
		left, right, found := strings.Cut(line, "-->")
		if !found {
			continue
		}
		right, _, _ = strings.Cut(strings.TrimSpace(right), " ")
		start, okStart := vttSeconds(strings.TrimSpace(left))
		end, okEnd := vttSeconds(right)
		return start, end, okStart && okEnd
	}
	return 0, 0, false
}

func vttSeconds(s string) (float64, bool) {
	parts := strings.Split(s, ":")
	if len(parts) < 2 || len(parts) > 3 {
		return 0, false
	}
	var total float64
	for _, p := range parts {
		n, err := strconv.ParseFloat(p, 64)
		if err != nil {
			return 0, false
		}
		total = total*60 + n
	}
	return total, true
}
