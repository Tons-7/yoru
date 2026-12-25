package transcode

import (
	"fmt"
	"io"
	"math"
	"os"
	"path/filepath"
)

const burnFilter = "subtitles=burn.ass:fontsdir=fonts"

func (b Burn) into(dir string) error {
	if b.Pictures > 0 {
		return nil
	}
	if err := copyInto(b.Subtitles, filepath.Join(dir, "burn.ass")); err != nil {
		return fmt.Errorf("subtitles to draw in: %w", err)
	}
	if b.Fonts == "" {
		return nil
	}
	fonts := filepath.Join(dir, "fonts")
	if err := os.MkdirAll(fonts, 0o755); err != nil {
		return err
	}
	entries, err := os.ReadDir(b.Fonts)
	if err != nil {
		return nil
	}
	for _, e := range entries {
		if !e.IsDir() {
			copyInto(filepath.Join(b.Fonts, e.Name()), filepath.Join(fonts, e.Name()))
		}
	}
	return nil
}

func copyInto(from, to string) error {
	in, err := os.Open(from)
	if err != nil {
		return err
	}
	defer in.Close()
	out, err := os.Create(to)
	if err != nil {
		return err
	}
	if _, err := io.Copy(out, in); err != nil {
		out.Close()
		return err
	}
	return out.Close()
}

func pictureOverlay(track int, delay float64, chain string) string {
	picture := "[0:V:0]"
	if chain != "" {
		picture = "[pic]"
		chain = "[0:V:0]" + chain + "[pic];"
	}
	return fmt.Sprintf("%s[0:%d]setpts=PTS+%.3f/TB[sub];[sub]%sscale2ref[s][base];[base][s]overlay=eof_action=pass[v]",
		chain, track, delay, picture)
}

const discShape = 16.0 / 9

func (s *Session) discFrame() []string {
	video := s.Info.Video
	if video == nil || video.Height <= 0 || math.Abs(video.Aspect()/discShape-1) < 0.02 {
		return nil
	}
	width, height := 0, 0
	for _, sub := range s.Info.Subtitles {
		if sub.Index == s.burnPictures {
			width, height = sub.Width, sub.Height
		}
	}
	if width == 0 && video.Width < 1280 || width*9 != height*16 {
		return nil
	}
	return []string{"pad=aspect=16/9:x=(ow-iw)/2:y=(oh-ih)/2"}
}
