package transcode

import (
	"bytes"
	"context"
	"errors"
	"io"
	"os"
	"strings"
	"time"
)

const (
	inputFormats = "matroska,mov,avi,mpegts,mpeg,ogg,asf,flv,ass,srt,webvtt,microdvd,mpl2,sami,subviewer,subviewer1"

	inputHeadWait = 2 * time.Second
)

var ErrNotVideo = errors.New("the file isn't a video")

func Input(source string) []string {
	protocols := "file"
	switch {
	case remote(source):
		protocols = "http,https,httpproxy,tls,tcp"
	case strings.HasPrefix(source, "pipe:"):
		protocols = "pipe"
	}
	return []string{"-protocol_whitelist", protocols, "-format_whitelist", inputFormats, "-i", source}
}

func startsAsText(ctx context.Context, source string) bool {
	ctx, cancel := context.WithTimeout(ctx, inputHeadWait)
	defer cancel()
	head := make([]byte, 16)
	var n int
	if remote(source) {
		n, _ = (&rangeReader{ctx: ctx, url: source}).ReadAt(head, 0)
	} else if f, err := os.Open(source); err == nil {
		n, _ = io.ReadFull(f, head)
		f.Close()
	}
	return textHead(head[:n])
}

func textHead(head []byte) bool {
	for _, mark := range []string{"\xEF\xBB\xBF", "\xFF\xFE", "\xFE\xFF"} {
		if bytes.HasPrefix(head, []byte(mark)) {
			return true
		}
	}
	if len(head) < 8 || bytes.HasPrefix(head, []byte("RIFF")) {
		return false
	}
	for _, c := range head[:8] {
		if (c < ' ' || c > '~') && c != '\n' && c != '\r' && c != '\t' {
			return false
		}
	}
	return true
}
