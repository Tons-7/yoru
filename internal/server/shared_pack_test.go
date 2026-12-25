package server

import (
	"context"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"testing"

	"yoru/internal/config"
	"yoru/internal/library"
	"yoru/internal/store"
	"yoru/internal/torrent"
	"yoru/internal/transcode"
)

func TestLeavingOneEpisodeOfAPackUnmarksOnlyThatOne(t *testing.T) {
	ffmpeg, ffprobe := ffmpegBinaries(t)
	episode := filepath.Join(t.TempDir(), "episode.mkv")
	if out, err := exec.Command(ffmpeg, "-y", "-hide_banner", "-loglevel", "error",
		"-f", "lavfi", "-i", "testsrc2=size=320x240:rate=24:duration=4",
		"-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", episode).CombinedOutput(); err != nil {
		t.Fatalf("make the episode: %v\n%s", err, out)
	}
	engine := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if strings.Contains(r.URL.Path, "/stream/") {
			http.ServeFile(w, r, episode)
			return
		}
		io.WriteString(w, `{"torrents":[]}`)
	}))
	t.Cleanup(engine.Close)
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	h := newHarness(t, config.Config{}, nil, func(d *Deps) {
		d.Playback = library.NewPlayback(d.Store, nil, torrent.NewClient(engine.URL), nil, t.TempDir(), log)
	})
	h.server.streams = transcode.NewManager(ffmpeg, ffprobe, t.TempDir(), "libx264", log)
	h.server.downloader = library.NewDownloader(h.store, library.NewPrefetcher(h.store, nil, nil, log), nil, log)
	ctx := context.Background()
	pack := strings.Repeat("a", 40)
	for i := range 3 {
		if err := h.store.RecordTorrent(ctx, store.TorrentRecord{InfoHash: pack, EngineID: 1, Name: "pack", AnimeID: 1,
			EpKey: strconv.Itoa(i + 1), FileIndex: i, FilePath: strconv.Itoa(i+1) + ".mkv", TotalSize: 100}); err != nil {
			t.Fatal(err)
		}
	}
	playing := func() (out []int) {
		t.Helper()
		entries, err := h.store.CacheEntries(ctx)
		if err != nil {
			t.Fatal(err)
		}
		for _, e := range entries {
			if e.Pinned {
				out = append(out, e.FileIndex)
			}
		}
		return out
	}
	for i := range 2 {
		if err := h.store.PinPlaying(ctx, 1, strconv.Itoa(i+1), pack, i); err != nil {
			t.Fatal(err)
		}
	}
	source := engine.URL + "/torrents/1/stream/1"
	if _, err := h.server.streams.OpenFor(ctx, sessionID(1, 2), source, "", nil, transcode.Want{}); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { h.server.streams.Close(sessionID(1, 2)) })
	if got := playing(); len(got) != 2 {
		t.Fatalf("files %v marked playing, want both", got)
	}

	h.server.leftEpisode(ctx, sessionID(1, 2), 1, 2)
	if got := playing(); len(got) != 2 {
		t.Fatalf("files %v marked playing; an episode still open was let go", got)
	}
	h.server.leftEpisode(ctx, sessionID(1, 1), 1, 1)
	if got := playing(); len(got) != 1 || got[0] != 1 {
		t.Errorf("files %v marked playing, want only the one a friend still watches", got)
	}
}

func TestAskingForAPausedEpisodeAgainStartsIt(t *testing.T) {
	h, _ := downloadsHarness(t)
	h.server.prefetch = library.NewPrefetcher(h.store, nil, nil, slog.New(slog.NewTextHandler(io.Discard, nil)))
	ctx := context.Background()
	for _, ask := range []struct {
		path, body string
		queued     any
	}{
		{"/api/download/episodes", `{"animeId":1,"episodes":[2,3]}`, float64(1)},
		{"/api/download", `{"animeId":1,"episode":2}`, true},
	} {
		if _, err := h.server.downloader.PauseEpisode(ctx, 1, "2", true); err != nil {
			t.Fatal(err)
		}
		code, body := h.call(t, "POST", ask.path, ask.body)
		if code != http.StatusAccepted || body["queued"] != ask.queued {
			t.Errorf("%s answered %d %v, want queued %v", ask.path, code, body, ask.queued)
		}
		items, err := h.store.QueuedDownloads(ctx)
		if err != nil {
			t.Fatal(err)
		}
		if items[0].Episode != 2 || items[0].State != "pending" {
			t.Errorf("after %s episode 2 is %+v, want it waiting to download", ask.path, items[0])
		}
	}
}
