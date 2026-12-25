package transcode

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"

	"yoru/internal/proc"
)

const (
	nearBefore = 30.0
	nearAfter  = 120.0
	nearLead   = 30.0
)

func NearCovers(read, at float64) bool {
	return at >= read-nearBefore && at < read+nearAfter-nearLead
}

func (s *Subtitles) Path(dir string, track int, codec string) string {
	return filepath.Join(dir, fmt.Sprintf("sub-%d.%s", track, subtitleExt(codec)))
}

func (s *Subtitles) ReadNear(ctx context.Context, source, dir string, track int, codec string, at float64) error {
	ctx, cancel := context.WithTimeout(ctx, aroundLimit)
	defer cancel()

	from := strconv.FormatFloat(max(0, at-nearBefore), 'f', 3, 64)
	to := strconv.FormatFloat(at+nearAfter, 'f', 3, 64)
	text, err := s.read(ctx, source, track, codec, []string{"-ss", from, "-copyts"}, []string{"-to", to})
	if err != nil {
		return fmt.Errorf("extract subtitle %d near %.0fs: %w", track, at, err)
	}
	return s.install(s.Path(dir, track, codec), text, false)
}

func (s *Subtitles) ReadWhole(ctx context.Context, source, dir string, track int, codec string) error {
	text, err := s.read(ctx, source, track, codec, []string{"-copyts"}, nil)
	if errors.Is(ctx.Err(), context.Canceled) {
		return ctx.Err()
	}
	if err != nil {
		if text = wholeLines(text); strings.Contains(text, "\nDialogue:") {
			err = errors.Join(err, s.install(s.Path(dir, track, codec), text, false))
		}
		return fmt.Errorf("extract subtitle %d: %w", track, err)
	}
	return s.install(s.Path(dir, track, codec), text, true)
}

func (s *Subtitles) read(ctx context.Context, source string, track int, codec string, before, after []string) (string, error) {
	args := append([]string{"-hide_banner", "-loglevel", "error", "-nostdin"}, before...)
	args = append(args, reconnectArgs(source)...)
	args = append(append(args, Input(source)...), "-map", fmt.Sprintf("0:%d", track))
	if isASS(codec) {
		args = append(args, "-c:s", "copy")
	} else {
		args = append(args, "-c:s", "ass")
	}
	args = append(append(args, after...), "-f", subtitleExt(codec), "pipe:1")

	var out bytes.Buffer
	var said tailBuffer
	cmd := proc.Hide(exec.CommandContext(ctx, s.ffmpeg.path(), args...))
	cmd.Stdout, cmd.Stderr = &out, &said
	err := cmd.Run()
	if err != nil {
		err = fmt.Errorf("%w: %s", err, strings.TrimSpace(said.String()))
	}
	return out.String(), err
}

func (s *Subtitles) install(path, text string, whole bool) error {
	if !strings.Contains(text, "[Events]") {
		return errors.New("no subtitle track came out")
	}
	one := s.lockPath(path)
	defer one.Unlock()

	have, err := os.ReadFile(path)
	if err == nil && !(whole && holdsAll(text, string(have))) {
		text = mergeASS(string(have), text)
	}
	if err != nil || text != string(have) {
		staging := path + ".read"
		if err := os.WriteFile(staging, []byte(text), 0o644); err != nil {
			return err
		}
		if err := renameOver(staging, path); err != nil {
			os.Remove(staging)
			return err
		}
	}
	if whole {
		s.mu.Lock()
		s.done[path] = struct{}{}
		s.mu.Unlock()
	}
	return nil
}

func holdsAll(text, have string) bool {
	_, all := splitASS(text)
	_, some := splitASS(have)
	in := make(map[string]bool, len(all))
	for _, line := range all {
		in[line] = true
	}
	for _, line := range some {
		if !in[line] {
			return false
		}
	}
	return true
}
