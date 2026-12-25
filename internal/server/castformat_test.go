package server

import (
	"bytes"
	"log/slog"
	"net/http"
	"net/url"
	"os"
	"os/exec"
	"strings"
	"testing"
	"time"

	"yoru/internal/library"
	"yoru/internal/sound"
	"yoru/internal/transcode"
)

func TestTheTVGetsAPictureEveryTVShows(t *testing.T) {
	for _, format := range []struct {
		name, box string
		encode    []string
		converted bool
	}{
		{"av1", "av01", []string{"-c:v", "libsvtav1", "-preset", "12", "-g", "48"}, true},
		{"vp9", "vp09", []string{"-c:v", "libvpx-vp9", "-deadline", "realtime", "-cpu-used", "8", "-g", "48"}, true},
		{"h264", "avc1", []string{"-c:v", "copy"}, false},
	} {
		t.Run(format.name, func(t *testing.T) {
			h, source := streamHarness(t)
			ffmpeg, _ := ffmpegBinaries(t)
			video, err := h.store.LocalEpisode(t.Context(), 1, 1)
			if err != nil {
				t.Fatal(err)
			}
			made := video.Path + ".new.mkv"
			args := append([]string{"-y", "-hide_banner", "-loglevel", "error", "-i", video.Path, "-map", "0", "-c", "copy"}, format.encode...)
			if out, err := exec.Command(ffmpeg, append(args, made)...).CombinedOutput(); err != nil {
				t.Fatalf("make the %s episode: %v\n%s", format.name, err, out)
			}
			if err := os.Rename(made, video.Path); err != nil {
				t.Fatal(err)
			}
			picture := func(root string) string {
				t.Helper()
				if code, _, body := h.fetch(t, "GET", root+"playlist.m3u8"); code != http.StatusOK {
					t.Fatalf("playlist answered %d: %.120s", code, body)
				}
				code, _, init := h.fetch(t, "GET", root+"init.mp4")
				if code != http.StatusOK {
					t.Fatalf("init answered %d", code)
				}
				for _, box := range []string{"avc1", "av01", "vp09", "hvc1"} {
					if bytes.Contains(init, []byte(box)) {
						return box
					}
				}
				return "nothing known"
			}

			code, opened := h.call(t, "POST", "/api/stream/open?id=1&episode=1&caps=av1,vp9,flac,opus,ch2&track=1&source="+source, "")
			if code != http.StatusOK {
				t.Fatalf("open answered %d: %v", code, opened)
			}
			page := opened["id"].(string)
			code, link := h.call(t, "POST", "/api/stream/"+page+"/cast", "")
			if code != http.StatusOK || link["burned"] != false || len(link["subtitles"].([]any)) != 1 {
				t.Fatalf("cast link: %d %v, want it with its text track", code, link)
			}
			playlist, _ := url.Parse(link["url"].(string))
			root := strings.TrimSuffix(playlist.Path, "playlist.m3u8")
			g, _ := h.server.openGrant(strings.Trim(strings.TrimPrefix(root, "/c/"), "/"), time.Now())
			sent := strings.TrimPrefix(g.Source, castPrefix)
			t.Cleanup(func() {
				h.server.streams.Close(sent)
				h.server.streams.Close(page)
			})
			if got := picture(root); got != "avc1" {
				t.Errorf("the TV gets %s, want avc1", got)
			}
			tv, ok := h.server.streams.Get(sent)
			if !ok || tv.AudioTrack() != 1 {
				t.Errorf("the TV's session %q doesn't play the audio chosen here", sent)
			}
			if own := sent != page; own != format.converted {
				t.Errorf("the TV plays %q beside the page's %q; own session %v, want %v", sent, page, own, format.converted)
			}
			if got := picture("/api/stream/" + page + "/"); got != format.box {
				t.Errorf("the page gets %s, want %s as before", got, format.box)
			}

			h.server.playback = library.NewPlayback(h.store, nil, nil, nil, t.TempDir(), slog.New(slog.DiscardHandler))
			queued := h.server.signGrant(grant{Source: castEpisodePrefix + "1-1:eng", Expires: time.Now().Add(time.Hour).Unix()})
			if got := picture("/c/" + queued + "/"); got != "avc1" {
				t.Errorf("an episode the TV opens by itself is %s, want avc1", got)
			}
			next := h.server.tvOpens[tvKey(1, 1, "eng", "")].id
			t.Cleanup(func() { h.server.streams.Close(next) })
		})
	}
}

func TestWhatEveryTVShows(t *testing.T) {
	for _, c := range []struct {
		codec string
		depth int
		copy  bool
		want  bool
	}{
		{"h264", 8, true, true}, {"av1", 8, true, false}, {"av1", 10, true, false}, {"vp9", 8, true, false},
		{"hevc", 10, true, false}, {"hevc", 10, false, true},
	} {
		session := &transcode.Session{
			Info: &transcode.MediaInfo{Video: &transcode.Stream{Codec: c.codec, BitDepth: c.depth}},
			Plan: transcode.Plan{VideoCopy: c.copy, Sound: sound.Options{}},
		}
		if got := everyTVShows(session); got != c.want {
			t.Errorf("%s %d-bit, copied %v: %v, want %v", c.codec, c.depth, c.copy, got, c.want)
		}
	}
}
