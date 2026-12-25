package transcode

import (
	"io"
	"log/slog"
	"os"
	"path/filepath"
	"slices"
	"testing"
	"time"

	"yoru/internal/sound"
)

func TestSheetSkipsNonKeyframesAndRemembersFailure(t *testing.T) {
	args := sheetArgs("ep.mkv", "fps=1/10", "out.jpg")
	i := slices.Index(args, "-skip_frame")
	if i < 0 || args[i+1] != "nokey" || slices.Index(args, "-i") < i {
		t.Fatalf("args = %v, want -skip_frame nokey before -i", args)
	}

	th := NewThumbnails(t.Context(), filepath.Join(t.TempDir(), "no-ffmpeg"), slog.New(slog.NewTextHandler(io.Discard, nil)))
	dir := t.TempDir()
	th.Generate("ep.mkv", dir, 1400, 16.0/9, false, false)
	deadline := time.Now().Add(5 * time.Second)
	for {
		th.mu.Lock()
		_, running := th.running[dir]
		failedAt := th.failed[dir]
		th.mu.Unlock()
		if !running && !failedAt.IsZero() {
			break
		}
		if time.Now().After(deadline) {
			t.Fatal("the failure was not recorded")
		}
		time.Sleep(20 * time.Millisecond)
	}

	th.Generate("ep.mkv", dir, 1400, 16.0/9, false, false)
	th.mu.Lock()
	_, running := th.running[dir]
	th.mu.Unlock()
	if running {
		t.Fatal("a sheet that just failed was started again")
	}

	old := time.Now().Add(-thumbRetry - time.Minute)
	th.mu.Lock()
	th.failed[dir] = old
	th.mu.Unlock()
	th.Generate("ep.mkv", dir, 1400, 16.0/9, false, false)
	deadline = time.Now().Add(5 * time.Second)
	for {
		th.mu.Lock()
		_, running = th.running[dir]
		failedAgain := th.failed[dir].After(old)
		th.mu.Unlock()
		if !running && failedAgain {
			break
		}
		if time.Now().After(deadline) {
			t.Fatal("an old failure should be tried again")
		}
		time.Sleep(20 * time.Millisecond)
	}
}

func TestSwitchToSoftwareDropsWhatTheHardwareEncoderWrote(t *testing.T) {
	s := &Session{dir: t.TempDir(), Segments: 6, encoder: "h264_nvenc", Plan: Plan{VideoCodec: "h264_nvenc"},
		log: slog.New(slog.NewTextHandler(io.Discard, nil))}
	os.WriteFile(s.InitPath(), []byte("nvenc"), 0o644)
	for n := range 3 {
		os.WriteFile(s.SegmentPath(n), []byte("x"), 0o644)
	}

	if was := s.stepDown(); was != "h264_nvenc" || s.Plan.VideoCodec != softwareEncoder || !s.fellBack {
		t.Fatalf("was %s, plan %+v, fellBack %v", was, s.Plan, s.fellBack)
	}
	if fileReady(s.InitPath()) {
		t.Error("the hardware encoder's init was kept for libx264's segments")
	}
	for n := range 3 {
		if fileReady(s.SegmentPath(n)) {
			t.Errorf("segment %d from the hardware encoder was kept", n)
		}
	}

	fresh := &Session{dir: t.TempDir(), Segments: 6, encoder: "h264_nvenc", Plan: Plan{VideoCodec: "h264_nvenc"}}
	if fresh.stepDown(); fresh.Plan.VideoCodec != softwareEncoder {
		t.Error("the switch did not happen")
	}
}

func TestANewerFormatStepsDownToTheGraphicsCard(t *testing.T) {
	hevc10 := &MediaInfo{Video: &Stream{Codec: "hevc", BitDepth: 10}, Audio: []Stream{{Codec: "aac", Channels: 2}}}
	caps := ParseCaps("av1-hw").withNewer(map[string]string{"av1": "av1_nvenc"})
	s := &Session{dir: t.TempDir(), Segments: 6, encoder: "h264_nvenc", Info: hevc10, caps: caps,
		Plan: planFor(hevc10, "h264_nvenc", 0, sound.Options{}, caps)}
	if s.Plan.VideoCodec != "av1_nvenc" {
		t.Fatalf("plan %s, want av1_nvenc", s.Plan.VideoCodec)
	}
	if was := s.stepDown(); was != "av1_nvenc" || s.Plan.VideoCodec != "h264_nvenc" || s.fellBack {
		t.Fatalf("was %s, now %s, fellBack %v; want h264_nvenc on the card", was, s.Plan.VideoCodec, s.fellBack)
	}
	if s.replan(); s.Plan.VideoCodec != "h264_nvenc" {
		t.Errorf("a replan went back to %s", s.Plan.VideoCodec)
	}
	if s.stepDown(); s.Plan.VideoCodec != softwareEncoder || !s.fellBack {
		t.Errorf("a second failure: %s, want the processor", s.Plan.VideoCodec)
	}

	m := &Manager{encoder: "h264_nvenc", newer: map[string]string{"av1": "av1_nvenc", "hevc": "hevc_nvenc"},
		log: slog.New(slog.NewTextHandler(io.Discard, nil))}
	m.abandon("av1_nvenc")
	if m.encoder != "h264_nvenc" || m.newer["av1"] != "" || m.newer["hevc"] != "hevc_nvenc" {
		t.Errorf("after AV1 failed: encoder %s, newer %v", m.encoder, m.newer)
	}
}

func TestCloseLeavesAReplacementSessionAlone(t *testing.T) {
	m := &Manager{sessions: map[string]*Session{}}
	oldDir, dir := t.TempDir(), t.TempDir()
	old := &Session{ID: "1-1", dir: oldDir, refs: 1}
	m.sessions["1-1"] = old

	m.mu.Lock()
	delete(m.sessions, "1-1")
	replacement := &Session{ID: "1-1", dir: dir, refs: 1}
	m.sessions["1-1"] = replacement
	m.mu.Unlock()

	if m.teardown("1-1", old) {
		t.Fatal("teardown said the id is free while a replacement owns it")
	}
	if _, err := os.Stat(dir); err != nil {
		t.Fatal("the replacement's directory was removed")
	}
	if _, err := os.Stat(oldDir); err == nil {
		t.Error("the closed session's own directory was left behind")
	}

	delete(m.sessions, "1-1")
	if !m.teardown("1-1", replacement) {
		t.Fatal("teardown of the last owner should free the id")
	}
	if _, err := os.Stat(dir); !os.IsNotExist(err) {
		t.Fatal("the last owner's directory was kept")
	}
}

func TestLiveSubtitlesOnlyForTorrentSources(t *testing.T) {
	if !liveSubtitlesWanted("http://127.0.0.1:5000/torrents/3/stream/0") {
		t.Error("a torrent source should get live subtitles")
	}
	if liveSubtitlesWanted(`D:\Anime\Show\ep.mkv`) || liveSubtitlesWanted("/api/local/5/stream") {
		t.Error("a whole file should not")
	}
}
