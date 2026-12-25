package server

import (
	"bytes"
	"context"
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"os/exec"
	"path/filepath"
	"reflect"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"yoru/internal/config"
	"yoru/internal/library"
	"yoru/internal/store"
	"yoru/internal/torrent"
	"yoru/internal/transcode"
)

func ffmpegBinaries(t *testing.T) (ffmpeg, ffprobe string) {
	t.Helper()
	root := os.Getenv("YORU_BIN")
	if root == "" {
		root = filepath.Join("..", "..", "bin")
	}
	suffix := ""
	if os.PathSeparator == '\\' {
		suffix = ".exe"
	}
	ffmpeg, ffprobe = filepath.Join(root, "ffmpeg"+suffix), filepath.Join(root, "ffprobe"+suffix)
	for _, p := range []string{ffmpeg, ffprobe} {
		if _, err := os.Stat(p); err != nil {
			t.Skipf("%s not present", p)
		}
	}
	return ffmpeg, ffprobe
}

const streamASS = `[Script Info]
ScriptType: v4.00+

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, Bold
Style: Default,Arial,48,&H00FFFFFF,0

[Events]
Format: Layer, Start, End, Style, Text
Dialogue: 0,0:00:01.00,0:00:05.00,Default,the first line
Dialogue: 0,0:00:06.00,0:00:19.00,Default,the second line
`

func streamHarness(t *testing.T) (*harness, string) {
	t.Helper()
	return streamHarnessWith(t, streamASS)
}

func streamHarnessWith(t *testing.T, ass string) (*harness, string) {
	t.Helper()
	ffmpeg, ffprobe := ffmpegBinaries(t)
	dir := t.TempDir()

	subs := filepath.Join(dir, "subs.ass")
	if err := os.WriteFile(subs, []byte(ass), 0o644); err != nil {
		t.Fatal(err)
	}
	episode := filepath.Join(dir, "Show - 01.mkv")
	out, err := exec.Command(ffmpeg, "-y", "-hide_banner", "-loglevel", "error",
		"-f", "lavfi", "-i", "testsrc2=size=320x240:rate=24:duration=20",
		"-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=20",
		"-f", "lavfi", "-i", "sine=frequency=880:sample_rate=48000:duration=20",
		"-i", subs,
		"-map", "0:v", "-map", "1:a", "-map", "2:a", "-map", "3:s",
		"-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", "-g", "48",
		"-c:a", "aac", "-c:s", "ass",
		"-metadata:s:a:0", "language=jpn", "-metadata:s:a:1", "language=eng",
		"-metadata:s:s:0", "language=eng", episode).CombinedOutput()
	if err != nil {
		t.Fatalf("make the episode: %v\n%s", err, out)
	}

	cache := filepath.Join(dir, "cache")
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	h := newHarness(t, config.Config{CacheDir: cache}, nil)
	h.server.streams = transcode.NewManager(ffmpeg, ffprobe, cache, "libx264", log)
	h.server.subtitles = transcode.NewSubtitles(ffmpeg)
	t.Cleanup(func() { h.server.streams.Close(sessionID(1, 1)) })

	ctx := context.Background()
	episodes := 12
	if _, err := h.store.ImportList(ctx,
		[]store.Anime{{ID: 1, Romaji: "Show", Synonyms: "[]", Genres: "[]", Episodes: &episodes}},
		nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	info, _ := os.Stat(episode)
	if _, err := h.store.SaveLocalFiles(ctx, 1, []store.LocalFile{
		{Path: episode, Size: info.Size(), AnimeID: 1, Episode: 1, Season: 1, Confidence: 1},
	}); err != nil {
		t.Fatal(err)
	}
	files, err := h.store.LocalFiles(ctx, 1, false, store.Paging{Page: 1, PerPage: 10})
	if err != nil || len(files.Items) != 1 {
		t.Fatalf("library files: %+v, %v", files.Items, err)
	}
	return h, fmt.Sprintf("/api/local/%d/stream", files.Items[0].ID)
}

func (h *harness) fetch(t *testing.T, method, target string) (int, http.Header, []byte) {
	t.Helper()
	req := httptest.NewRequest(method, target, nil)
	req.RemoteAddr = "127.0.0.1:12345"
	req.Host = "127.0.0.1:4321"
	rec := httptest.NewRecorder()
	h.handler.ServeHTTP(rec, req)
	return rec.Code, rec.Header(), rec.Body.Bytes()
}

func TestYourOwnFileThatWontOpenMayStillBeCopying(t *testing.T) {
	h, source := streamHarness(t)
	files, err := h.store.LocalFiles(t.Context(), 1, false, store.Paging{Page: 1, PerPage: 10})
	if err != nil || len(files.Items) != 1 {
		t.Fatalf("library files: %+v, %v", files.Items, err)
	}
	if err := os.WriteFile(files.Items[0].Path, make([]byte, 1<<20), 0o644); err != nil {
		t.Fatal(err)
	}
	code, out := h.call(t, "POST", "/api/stream/open?id=1&episode=1&source="+source, "")
	if words, _ := out["error"].(string); code != http.StatusUnprocessableEntity || !strings.Contains(words, "still being copied") {
		t.Errorf("open answered %d %q; want it to say the file may still be copying", code, words)
	}
}

func TestAnEpisodeStreamsFromOpenToClose(t *testing.T) {
	h, source := streamHarness(t)

	code, opened := h.call(t, "POST", "/api/stream/open?id=1&episode=1&source="+source, "")
	if code != http.StatusOK {
		t.Fatalf("open answered %d: %v", code, opened)
	}
	if d, _ := opened["duration"].(float64); d < 19 || d > 21 {
		t.Errorf("duration %v, want about 20", opened["duration"])
	}
	if tracks, _ := opened["audio"].([]any); len(tracks) != 2 {
		t.Errorf("%d audio tracks reported, want 2", len(tracks))
	}
	subs, _ := opened["subtitles"].([]any)
	if len(subs) != 1 {
		t.Fatalf("%d subtitle tracks reported, want 1", len(subs))
	}
	base := "/api/stream/" + opened["id"].(string)
	if opened["playlist"] != base+"/playlist.m3u8" {
		t.Errorf("playlist is %v", opened["playlist"])
	}

	code, _, playlist := h.fetch(t, "GET", base+"/playlist.m3u8")
	if code != http.StatusOK || !bytes.HasPrefix(playlist, []byte("#EXTM3U")) {
		t.Fatalf("playlist answered %d: %.80s", code, playlist)
	}
	var first string
	for line := range strings.SplitSeq(string(playlist), "\n") {
		if line = strings.TrimSpace(line); line != "" && !strings.HasPrefix(line, "#") {
			first = line
			break
		}
	}
	if first == "" {
		t.Fatalf("the playlist names no segment:\n%s", playlist)
	}

	code, _, init := h.fetch(t, "GET", base+"/init.mp4")
	if code != http.StatusOK || !bytes.Contains(init[:min(len(init), 64)], []byte("ftyp")) {
		t.Fatalf("init answered %d with %d bytes that are not an mp4 header", code, len(init))
	}
	code, _, segment := h.fetch(t, "GET", base+"/"+first)
	if code != http.StatusOK || !bytes.Contains(segment[:min(len(segment), 256)], []byte("moof")) {
		t.Fatalf("segment %s answered %d with %d bytes that are not a fragment", first, code, len(segment))
	}

	code, header, track := h.fetch(t, "GET", subs[0].(map[string]any)["url"].(string))
	if code != http.StatusOK || !bytes.Contains(track, []byte("the first line")) || !bytes.Contains(track, []byte("the second line")) {
		t.Fatalf("subtitles answered %d: %.200s", code, track)
	}
	if header.Get("X-Yoru-Complete") != "true" {
		t.Error("a library file's subtitles were not marked complete")
	}

	if code, _, _ := h.fetch(t, "GET", base+"/health"); code != http.StatusOK {
		t.Errorf("health answered %d", code)
	}

	if code, body := h.call(t, "DELETE", base, ""); code != http.StatusOK || body["closed"] != true {
		t.Fatalf("close answered %d %v", code, body)
	}
	if code, _, _ := h.fetch(t, "GET", base+"/playlist.m3u8"); code != http.StatusNotFound {
		t.Errorf("a closed session's playlist answered %d, want 404", code)
	}
}

func TestSeekPicturesAreKeptOnlyUnderAVersion(t *testing.T) {
	h, source := streamHarness(t)
	code, opened := h.call(t, "POST", "/api/stream/open?id=1&episode=1&source="+source, "")
	if code != http.StatusOK {
		t.Fatalf("open answered %d: %v", code, opened)
	}
	id := opened["id"].(string)
	url := "/api/stream/" + id + "/thumbs.jpg"
	if code, _, _ := h.fetch(t, "GET", url+"?v=1"); code != http.StatusNotFound {
		t.Fatalf("with no pictures made yet it answered %d, want 404", code)
	}

	session, ok := h.server.streams.Get(id)
	if !ok {
		t.Fatal("the stream is not open")
	}
	dir := h.server.thumbDir(t.Context(), session)
	for _, sheet := range []struct{ file, body string }{{"partial.jpg", "some pictures"}, {"thumbs.jpg", "every picture"}} {
		if err := os.WriteFile(filepath.Join(dir, sheet.file), []byte(sheet.body), 0o644); err != nil {
			t.Fatal(err)
		}
		for query, want := range map[string]string{"?v=1": "private, max-age=86400, immutable", "": "no-store"} {
			code, header, body := h.fetch(t, "GET", url+query)
			if code != http.StatusOK || string(body) != sheet.body || header.Get("Content-Type") != "image/jpeg" {
				t.Errorf("%s%s answered %d %s %q", sheet.file, query, code, header.Get("Content-Type"), body)
			}
			if got := header.Get("Cache-Control"); got != want {
				t.Errorf("%s%s has Cache-Control %q, want %q", sheet.file, query, got, want)
			}
		}
	}
}

func TestWatchingAnEpisodeOnDiskDoesNotHoldTheQueue(t *testing.T) {
	h, source := streamHarness(t)
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	h.server.downloader = library.NewDownloader(h.store, library.NewPrefetcher(h.store, nil, nil, log), nil, log)

	if code, body := h.call(t, "POST", "/api/stream/open?id=1&episode=1&source="+source, ""); code != http.StatusOK {
		t.Fatalf("open answered %d: %v", code, body)
	}
	if h.server.downloader.Held() {
		t.Fatal("the queue stood down for an episode that is whole on disk")
	}
}

func TestVoiceBoostOnOpenAndMidStream(t *testing.T) {
	h, source := streamHarness(t)

	code, opened := h.call(t, "POST", "/api/stream/open?id=1&episode=1&source="+source+"&voice=medium&night=true", "")
	snd, _ := opened["sound"].(map[string]any)
	if code != http.StatusOK || snd["voice"] != "medium" || snd["night"] != true || snd["mono"] != false {
		t.Fatalf("open answered %d: %v", code, opened)
	}
	if plan, _ := opened["plan"].(map[string]any); plan["audioCopy"] != false {
		t.Errorf("plan = %v, want an audio encode with the lift", plan)
	}
	base := "/api/stream/" + opened["id"].(string)

	code, body := h.call(t, "POST", base+"/sound?voice=high", "")
	snd, _ = body["sound"].(map[string]any)
	if code != http.StatusOK || snd["voice"] != "high" || snd["night"] != true || body["changed"] != true {
		t.Fatalf("switch answered %d %v", code, body)
	}
	if _, body := h.call(t, "POST", base+"/sound?voice=high", ""); body["changed"] != false {
		t.Errorf("the same level again was a change: %v", body)
	}
	if code, _ := h.call(t, "POST", base+"/sound?voice=loud", ""); code != http.StatusBadRequest {
		t.Errorf("an unknown level answered %d, want 400", code)
	}
	if code, _, _ := h.fetch(t, "GET", base+"/init.mp4"); code != http.StatusOK {
		t.Errorf("init after the switch answered %d", code)
	}
	_, body = h.call(t, "POST", base+"/sound?voice=off&night=false&mono=true&boost=high", "")
	snd, _ = body["sound"].(map[string]any)
	if snd["voice"] != "" || snd["night"] != false || snd["mono"] != true || snd["boost"] != "high" {
		t.Errorf("off+mono+boost answered %v", body)
	}
	if code, _ := h.call(t, "POST", base+"/sound?boost=max", ""); code != http.StatusBadRequest {
		t.Errorf("an unknown boost answered %d, want 400", code)
	}
}

func TestHealthSaysHowItIsPlayedNow(t *testing.T) {
	h, source := streamHarness(t)
	code, opened := h.call(t, "POST", "/api/stream/open?id=1&episode=1&source="+source, "")
	if code != http.StatusOK {
		t.Fatalf("open answered %d: %v", code, opened)
	}
	base := "/api/stream/" + opened["id"].(string)
	_, health := h.call(t, "GET", base+"/health", "")
	before, _ := health["plan"].(map[string]any)
	if then, _ := opened["plan"].(map[string]any); before == nil || before["audioCopy"] != then["audioCopy"] {
		t.Fatalf("health plan = %v, opened with %v", before, opened["plan"])
	}
	if before["audioCopy"] != true {
		t.Fatalf("the sample's sound should be copied, plan %v", before)
	}
	h.call(t, "POST", base+"/sound?voice=high", "")
	_, health = h.call(t, "GET", base+"/health", "")
	if now, _ := health["plan"].(map[string]any); now["audioCopy"] != false {
		t.Errorf("health plan after a voice boost = %v, want the sound converted", now)
	}
}

func TestStreamRefusesSegmentsThatCannotExist(t *testing.T) {
	h, source := streamHarness(t)
	if code, body := h.call(t, "POST", "/api/stream/open?id=1&episode=1&source="+source, ""); code != http.StatusOK {
		t.Fatalf("open answered %d: %v", code, body)
	}
	base := "/api/stream/" + sessionID(1, 1)

	if code, _, _ := h.fetch(t, "GET", base+"/9999.mp4"); code != http.StatusNotFound {
		t.Errorf("a segment past the end answered %d, want 404", code)
	}
	if code, _, _ := h.fetch(t, "GET", base+"/nonsense.mp4"); code != http.StatusBadRequest {
		t.Errorf("a malformed segment answered %d, want 400", code)
	}
	if code, _, _ := h.fetch(t, "GET", base+"/subtitle/99"); code != http.StatusNotFound {
		t.Errorf("a subtitle track that does not exist answered %d, want 404", code)
	}
}

func TestStreamOpenRefusesWhatItCannotPlay(t *testing.T) {
	h, source := streamHarness(t)
	for target, want := range map[string]int{
		"/api/stream/open?episode=1&source=" + source:                  http.StatusBadRequest,
		"/api/stream/open?id=1&episode=1":                              http.StatusBadRequest,
		"/api/stream/open?id=1&episode=1&source=/api/local/999/stream": http.StatusBadRequest,
		"/api/stream/open?id=1&episode=1&source=C:/Windows/win.ini":    http.StatusBadRequest,
		"/api/stream/open?id=1&episode=1&source=http://example.com/a":  http.StatusBadRequest,
	} {
		if code, body := h.call(t, "POST", target, ""); code != want {
			t.Errorf("%s answered %d %v, want %d", target, code, body, want)
		}
	}
	if code, _, _ := h.fetch(t, "GET", "/api/stream/1-1/playlist.m3u8"); code != http.StatusNotFound {
		t.Errorf("a session never opened answered %d, want 404", code)
	}

	bare := newHarness(t, config.Config{}, nil)
	if code, _ := bare.call(t, "POST", "/api/stream/open?id=1&episode=1&source="+source, ""); code != http.StatusServiceUnavailable {
		t.Errorf("open without a transcoder answered %d, want 503", code)
	}
}

func TestLoadedCoversAWholeLibraryFile(t *testing.T) {
	h, source := streamHarness(t)
	code, opened := h.call(t, "POST", "/api/stream/open?id=1&episode=1&source="+source, "")
	if code != http.StatusOK {
		t.Fatalf("open answered %d: %v", code, opened)
	}
	code, body := h.call(t, "GET", "/api/stream/"+opened["id"].(string)+"/loaded", "")
	if code != http.StatusOK || body["complete"] != true {
		t.Fatalf("loaded answered %d %v", code, body)
	}
	ranges, _ := body["ranges"].([]any)
	if len(ranges) != 1 {
		t.Fatalf("ranges = %v, want one stretch", body["ranges"])
	}
	stretch, _ := ranges[0].([]any)
	if stretch[0] != float64(0) || stretch[1].(float64) < 19 {
		t.Errorf("stretch = %v, want the whole twenty seconds", stretch)
	}
}

func TestAskingForPreviewsDoesNotKeepAStreamOpen(t *testing.T) {
	h, source := streamHarness(t)
	code, opened := h.call(t, "POST", "/api/stream/open?id=1&episode=1&keep=1&source="+source, "")
	if code != http.StatusOK {
		t.Fatalf("open answered %d: %v", code, opened)
	}
	id := opened["id"].(string)
	session, ok := h.server.streams.Peek(id)
	if !ok {
		t.Fatal("the stream is not open")
	}
	used := func() string {
		return fmt.Sprint(reflect.ValueOf(session).Elem().FieldByName("touched"))
	}
	before := used()
	time.Sleep(20 * time.Millisecond)
	if code, body := h.call(t, "GET", "/api/stream/"+id+"/thumbnails", ""); code != http.StatusOK {
		t.Fatalf("thumbnails answered %d %v", code, body)
	}
	if after := used(); after != before {
		t.Errorf("asking for previews counted as watching: %s, then %s", before, after)
	}
	if code, _ := h.call(t, "GET", "/api/stream/9-9/thumbnails", ""); code != http.StatusNotFound {
		t.Errorf("previews of a stream that is not open answered %d, want 404", code)
	}
}

func TestLoadedSecondsSpreadBytesOverTheEpisode(t *testing.T) {
	got := loadedSeconds(torrent.FileRanges{Length: 1000, Ranges: []torrent.ByteRange{{From: 0, To: 250}, {From: 500, To: 1000}}}, 100)
	if len(got) != 2 || got[0] != [2]float64{0, 25} || got[1] != [2]float64{50, 100} {
		t.Errorf("got %v", got)
	}
	if n := len(loadedSeconds(torrent.FileRanges{}, 100)); n != 0 {
		t.Errorf("no length, yet %d stretches", n)
	}
}

func TestStreamOpenPinsThePlayingTorrent(t *testing.T) {
	h, source := streamHarness(t)
	ctx := context.Background()
	if err := h.store.RecordTorrent(ctx, store.TorrentRecord{InfoHash: "held", EngineID: 1, Name: "held", AnimeID: 1,
		EpKey: "1", FilePath: "Show - 01.mkv", TotalSize: 100}); err != nil {
		t.Fatal(err)
	}
	if err := h.store.SetCacheBytes(ctx, "held", 0, 100, true); err != nil {
		t.Fatal(err)
	}
	if code, body := h.call(t, "POST", "/api/stream/open?id=1&episode=1&source="+source, ""); code != http.StatusOK {
		t.Fatalf("open answered %d: %v", code, body)
	}
	entries, err := h.store.CacheEntries(ctx)
	if err != nil {
		t.Fatal(err)
	}
	for _, e := range entries {
		if e.InfoHash == "held" {
			if !e.Pinned {
				t.Fatal("the episode playing in the browser is not pinned against deletion")
			}
			return
		}
	}
	t.Fatal("the held download vanished")
}

func TestOpeningAgainKeepsOtherDownloadsOutOfTheWay(t *testing.T) {
	h, local := streamHarness(t)
	ctx := t.Context()
	files, err := h.store.LocalFiles(ctx, 1, false, store.Paging{Page: 1, PerPage: 10})
	if err != nil {
		t.Fatal(err)
	}
	var paused atomic.Int32
	engine := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch {
		case r.URL.Path == "/torrents":
			io.WriteString(w, `{"torrents":[{"id":1,"info_hash":"held","name":"held"},{"id":2,"info_hash":"other","name":"other"}]}`)
		case r.URL.Path == "/torrents/2/pause":
			paused.Add(1)
			io.WriteString(w, `{}`)
		case strings.Contains(r.URL.Path, "/stream/"):
			http.ServeFile(w, r, files.Items[0].Path)
		default:
			io.WriteString(w, `{"state":"live","total_bytes":100,"progress_bytes":30}`)
		}
	}))
	t.Cleanup(engine.Close)
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	h.server.playback = library.NewPlayback(h.store, nil, torrent.NewClient(engine.URL), nil, t.TempDir(), log)
	episodes := 12
	if _, err := h.store.ImportList(ctx, []store.Anime{{ID: 2, Romaji: "Other", Synonyms: "[]", Genres: "[]", Episodes: &episodes}}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	for i, hash := range []string{"held", "other"} {
		if err := h.store.RecordTorrent(ctx, store.TorrentRecord{InfoHash: hash, EngineID: i + 1, Name: hash, AnimeID: i + 1,
			EpKey: "1", FilePath: "Show - 01.mkv", TotalSize: 100}); err != nil {
			t.Fatal(err)
		}
		if err := h.store.SetCacheBytes(ctx, hash, 0, 30, false); err != nil {
			t.Fatal(err)
		}
	}

	open := func(source string) {
		t.Helper()
		if code, body := h.call(t, "POST", "/api/stream/open?id=1&episode=1&source="+url.QueryEscape(source), ""); code != http.StatusOK {
			t.Fatalf("open answered %d: %v", code, body)
		}
	}
	open(local)
	if paused.Load() != 0 {
		t.Error("playing your own file paused a download")
	}
	h.server.streams.Close(sessionID(1, 1))
	open(engine.URL + "/torrents/1/stream/0")
	if paused.Load() == 0 {
		t.Error("the other download goes on taking the line from the episode being opened")
	}
}

func TestAnOpenFinishingAfterTheCloseLetsTheEpisodeGo(t *testing.T) {
	engine := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		io.WriteString(w, `{"torrents":[]}`)
	}))
	t.Cleanup(engine.Close)
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	h := newHarness(t, config.Config{Addr: "127.0.0.1:4321"}, nil, func(d *Deps) {
		d.Playback = library.NewPlayback(d.Store, nil, torrent.NewClient(engine.URL), nil, t.TempDir(), log)
	})
	h.server.streams = transcode.NewManager("ffmpeg", "ffprobe", t.TempDir(), "libx264", log)
	h.server.downloader = library.NewDownloader(h.store, library.NewPrefetcher(h.store, nil, nil, log), nil, log)
	ctx := t.Context()
	if err := h.store.RecordTorrent(ctx, store.TorrentRecord{InfoHash: "late", EngineID: 1, Name: "late", AnimeID: 1,
		EpKey: "1", FilePath: "Show - 01.mkv", TotalSize: 100}); err != nil {
		t.Fatal(err)
	}
	if err := h.store.SetCacheBytes(ctx, "late", 0, 30, false); err != nil {
		t.Fatal(err)
	}

	gone := &transcode.Session{ID: sessionID(1, 1), Source: engine.URL + "/torrents/1/stream/0"}
	if h.server.keepOpened(ctx, gone, 1, 1) {
		t.Fatal("an open kept a session that had already closed")
	}
	entries, err := h.store.CacheEntries(ctx)
	if err != nil {
		t.Fatal(err)
	}
	for _, e := range entries {
		if e.InfoHash == "late" && e.Pinned {
			t.Error("the episode stays marked playing after its player left")
		}
	}
	if h.server.downloader.Watching() {
		t.Error("the queue still waits on an episode nobody is watching")
	}
}
