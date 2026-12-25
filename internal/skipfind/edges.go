package skipfind

import (
	"bytes"
	"context"
	"fmt"
	"math"
	"os/exec"
	"regexp"
	"strconv"

	"yoru/internal/proc"
	"yoru/internal/transcode"
)

const (
	SnapReach = 3.0
	songSide  = 2.5
)

type Quiet struct{ Start, End float64 }

var (
	quietStart = regexp.MustCompile(`silence_start:\s*(-?[\d.]+)`)
	quietEnd   = regexp.MustCompile(`silence_end:\s*([\d.]+)`)
)

func SnapWindow(at float64) (from, length float64) {
	from = max(0, at-SnapReach-songSide)
	return from, at + SnapReach + songSide - from
}

func Silences(ctx context.Context, ffmpeg, path string, start, length float64) ([]Quiet, error) {
	args := append([]string{"-hide_banner", "-nostats",
		"-ss", fmt.Sprintf("%.3f", start), "-t", fmt.Sprintf("%.3f", length)}, transcode.Input(path)...)
	cmd := proc.Background(exec.CommandContext(ctx, ffmpeg, append(args,
		"-vn", "-sn", "-dn", "-af", "silencedetect=n=-45dB:d=0.25", "-f", "null", "-")...))
	var stderr bytes.Buffer
	cmd.Stderr = &stderr
	if err := cmd.Run(); err != nil {
		return nil, fmt.Errorf("silences: %v: %s", err, lastLine(stderr.Bytes()))
	}
	return parseSilences(stderr.String(), start, length), nil
}

func parseSilences(log string, start, length float64) []Quiet {
	num := func(s string) float64 {
		f, _ := strconv.ParseFloat(s, 64)
		return start + max(0, f)
	}
	starts, ends := quietStart.FindAllStringSubmatch(log, -1), quietEnd.FindAllStringSubmatch(log, -1)
	out := make([]Quiet, 0, len(starts))
	for i, m := range starts {
		end := start + length
		if i < len(ends) {
			end = num(ends[i][1])
		}
		out = append(out, Quiet{Start: num(m[1]), End: end})
	}
	return out
}

func Snap(quiet []Quiet, at float64, isStart bool, from, to float64) (float64, bool) {
	best, found := at, false
	for i, q := range quiet {
		t := q.Start
		if isStart {
			t = q.End
		}
		if math.Abs(t-at) > SnapReach || !songAt(quiet, i, t, isStart, from, to) {
			continue
		}
		if !found || math.Abs(t-at) < math.Abs(best-at) {
			best, found = t, true
		}
	}
	return best, found
}

func songAt(quiet []Quiet, self int, t float64, isStart bool, from, to float64) bool {
	lo, hi := t-songSide, t
	if isStart {
		lo, hi = t, t+songSide
	}
	if lo < from || hi > to {
		return false
	}
	for i, q := range quiet {
		if i != self && q.Start < hi && q.End > lo {
			return false
		}
	}
	return true
}

func lastLine(b []byte) string {
	b = bytes.TrimSpace(b)
	if i := bytes.LastIndexByte(b, '\n'); i >= 0 {
		return string(b[i+1:])
	}
	return string(b)
}
