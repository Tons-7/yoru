package server

import (
	"encoding/json"
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"

	"golang.org/x/net/websocket"

	"yoru/internal/config"
	"yoru/internal/library"
	"yoru/internal/metadata"
	"yoru/internal/store"
	"yoru/internal/transcode"
)

func TestSkipsAreFoundInTheFileBeingWatched(t *testing.T) {
	h, source := streamHarness(t)
	ctx := t.Context()
	watched, err := h.store.LocalEpisode(ctx, 1, 1)
	if err != nil {
		t.Fatal(err)
	}
	better := filepath.Join(filepath.Dir(watched.Path), "Show - 01 [1080p].mkv")
	if _, err := h.store.SaveLocalFiles(ctx, 1, []store.LocalFile{
		{Path: better, Size: 9, AnimeID: 1, Episode: 1, Season: 1, Confidence: 1, Resolution: "1080p"},
		{Path: watched.Path, Size: watched.Size, AnimeID: 1, Episode: 1, Season: 1, Confidence: 1},
	}); err != nil {
		t.Fatal(err)
	}
	if path, _ := h.server.episodeOnDisk(ctx, 1, 1); path != better {
		t.Fatalf("with nothing playing: %q, want the better copy", path)
	}
	if code, out := h.call(t, "POST", "/api/stream/open?id=1&episode=1&source="+source, ""); code != http.StatusOK {
		t.Fatalf("open: %d %v", code, out)
	}
	if path, ok := h.server.episodeOnDisk(ctx, 1, 1); !ok || path != watched.Path {
		t.Errorf("while the other copy plays: %q, want %q", path, watched.Path)
	}
}

func TestSkipsAreFoundInTheWatchedDownloadOnceItIsWhole(t *testing.T) {
	h, stream := packHarness(t)
	ctx := t.Context()
	h.server.cfg.CacheDir = t.TempDir()
	download := filepath.Join(h.server.cfg.CacheDir, "pack", "Show - 01.mkv")
	if err := os.MkdirAll(filepath.Dir(download), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(download, []byte("video"), 0o644); err != nil {
		t.Fatal(err)
	}
	own := filepath.Join(t.TempDir(), "Show - 01.mkv")
	if _, err := h.store.SaveLocalFiles(ctx, 1, []store.LocalFile{
		{Path: own, Size: 1, AnimeID: 1, Episode: 1, Season: 1, Confidence: 1},
	}); err != nil {
		t.Fatal(err)
	}
	if _, err := h.server.streams.Open(ctx, sessionID(1, 1), stream+"0"); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { h.server.streams.Close(sessionID(1, 1)) })

	if path, playing := h.server.playedOnDisk(ctx, 1, 1); path != "" || !playing {
		t.Errorf("a download still arriving: %q, %v", path, playing)
	}
	if path, _ := h.server.episodeOnDisk(ctx, 1, 1); path != own {
		t.Errorf("until it is whole: %q, want the file of your own", path)
	}
	if err := h.store.SetCacheBytes(ctx, "pack", 0, 100, true); err != nil {
		t.Fatal(err)
	}
	if path, _ := h.server.episodeOnDisk(ctx, 1, 1); path != download {
		t.Errorf("once whole: %q, want the download being watched", path)
	}
}

func TestAMarkIsSharedOnceItHasSettled(t *testing.T) {
	was := markSettles
	markSettles = time.Second
	t.Cleanup(func() { markSettles = was })
	var mu sync.Mutex
	var sent []float64
	down := false
	site := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Method == http.MethodGet {
			io.WriteString(w, `{"found":false}`)
			return
		}
		mu.Lock()
		defer mu.Unlock()
		if down {
			w.WriteHeader(http.StatusBadGateway)
			return
		}
		var body struct {
			StartTime float64 `json:"startTime"`
		}
		json.NewDecoder(r.Body).Decode(&body)
		sent = append(sent, body.StartTime)
		io.WriteString(w, `{"message":"ok"}`)
	}))
	t.Cleanup(site.Close)
	meta := metadata.New()
	meta.SetURL("aniskip", site.URL)
	meta.SetURL("aniskip-base", site.URL)
	h := newHarness(t, config.Config{}, nil, func(d *Deps) {
		d.Enricher = library.NewEnricher(d.Store, meta, slog.New(slog.DiscardHandler))
	})
	mal := 100
	if _, err := h.store.ImportList(t.Context(), []store.Anime{{ID: 1, Romaji: "Show", MalID: &mal}}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	if err := h.store.SetSetting(t.Context(), "skips.share", "true"); err != nil {
		t.Fatal(err)
	}
	mark := func(start int) {
		t.Helper()
		body := fmt.Sprintf(`{"animeId":1,"episode":1,"kind":"op","start":%d,"end":%d,"duration":1440}`, start, start+90)
		if code, out := h.call(t, "POST", "/api/episode/skips/mark", body); code != http.StatusOK {
			t.Fatalf("mark: %d %v", code, out)
		}
	}
	got := func() []float64 {
		mu.Lock()
		defer mu.Unlock()
		return slices.Clone(sent)
	}

	mark(100)
	skipsOf(t, h, 1440)
	if code, out := h.call(t, "POST", "/api/episode/skips/forget", `{"animeId":1,"episode":1}`); code != http.StatusOK {
		t.Fatalf("forget: %d %v", code, out)
	}
	mark(200)
	mark(300)
	until(t, "the mark to be sent", func() bool { return len(got()) > 0 })
	time.Sleep(2 * markSettles)
	if all := got(); !slices.Equal(all, []float64{300}) {
		t.Fatalf("sent %v, want only the mark that stayed", all)
	}

	mu.Lock()
	down = true
	mu.Unlock()
	mark(400)
	time.Sleep(2 * markSettles)
	mu.Lock()
	down = false
	mu.Unlock()
	until(t, "the mark to be sent after AniSkip came back", func() bool {
		skipsOf(t, h, 1440)
		return slices.Equal(got(), []float64{300, 400})
	})
}

func TestARepeatedChatLineIsPostedOnce(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	room, _ := openRoom(t, h)
	seat(room, "sam", true)
	for range 2 {
		if code, out := act(t, h, "host", "ht", `"type":"chat","text":"hello","key":"k1"`); code != http.StatusOK {
			t.Fatalf("chat: %d %v", code, out)
		}
	}
	act(t, h, "sam", "samt", `"type":"chat","text":"hello","key":"k1"`)
	act(t, h, "host", "ht", `"type":"chat","text":"hello","key":"k2"`)
	act(t, h, "host", "ht", `"type":"chat","text":"hello"`)
	act(t, h, "host", "ht", `"type":"chat","text":"hello"`)
	if len(room.chats) != 5 {
		t.Errorf("%d lines, want 5: the same send twice counts once, other people and other sends count", len(room.chats))
	}
}

func TestChatMissedWhileAwayArrivesOnReturn(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	room, _ := openRoom(t, h)
	seat(room, "sam", false)
	srv := httptest.NewServer(h.handler)
	t.Cleanup(srv.Close)
	for i := 1; i <= 3; i++ {
		act(t, h, "host", "ht", fmt.Sprintf(`"type":"chat","text":"line %d"`, i))
	}
	act(t, h, "host", "ht", `"type":"reaction","message":3,"text":"🔥"`)
	if view := room.view(); view["said"] != 3 {
		t.Errorf("the room says %v lines were said, want 3", view["said"])
	}

	back := dialRoom(t, srv.URL, "sam", "samt&said=1")
	for _, want := range []string{"line 2", "line 3"} {
		msg := hears(t, back, "chat")
		if !strings.Contains(msg, want) || strings.Contains(msg, "🔥") != (want == "line 3") {
			t.Errorf("heard %s, want %q", msg, want)
		}
	}
	back.Close()

	fresh := dialRoom(t, srv.URL, "sam", "samt")
	hears(t, fresh, "room")
	act(t, h, "host", "ht", `"type":"chat","text":"line 4"`)
	var msg string
	for !strings.Contains(msg, `"type":"chat"`) {
		if err := websocket.Message.Receive(fresh, &msg); err != nil {
			t.Fatal(err)
		}
	}
	if !strings.Contains(msg, "line 4") {
		t.Errorf("a new page heard %s, want no old lines", msg)
	}
}

func TestOpeningWithTheEpisodesDriveGoneNamesTheDrive(t *testing.T) {
	h, source := streamHarness(t)
	gone := filepath.Join(t.TempDir(), "a file, so no folder fits in it")
	if err := os.WriteFile(gone, nil, 0o644); err != nil {
		t.Fatal(err)
	}
	away := filepath.Join(gone, "episodes")
	ffmpeg, ffprobe := ffmpegBinaries(t)
	h.server.streams = transcode.NewManager(ffmpeg, ffprobe, away, "libx264", slog.New(slog.DiscardHandler))
	h.server.cfg.CacheDir = away
	code, out := h.call(t, "POST", "/api/stream/open?id=1&episode=1&source="+source, "")
	if words, _ := out["error"].(string); code < 400 || !strings.Contains(words, "episodes folder can't be reached") {
		t.Errorf("open: %d %v", code, out)
	}
}

func TestReopeningStartsConvertingWhereYouAre(t *testing.T) {
	h, source := streamHarness(t)
	code, out := h.call(t, "POST", "/api/stream/open?id=1&episode=1&at=15&source="+source, "")
	if code != http.StatusOK {
		t.Fatalf("open: %d %v", code, out)
	}
	session, _ := h.server.streams.Get(out["id"].(string))
	last := session.SegmentAt(15)
	if last == 0 {
		t.Fatalf("one piece only: %d", session.Segments)
	}
	if err := session.WaitSegment(t.Context(), last, 30*time.Second); err != nil {
		t.Fatal(err)
	}
	if first, err := session.OpenSegment(0); err == nil {
		first.Close()
		t.Error("the beginning was converted too")
	}
}

func TestFontsBesideTheVideoReachItsSubtitleFile(t *testing.T) {
	h, source := streamHarness(t)
	video, err := h.store.LocalEpisode(t.Context(), 1, 1)
	if err != nil {
		t.Fatal(err)
	}
	fonts := filepath.Join(filepath.Dir(video.Path), "Fonts")
	if err := os.MkdirAll(fonts, 0o755); err != nil {
		t.Fatal(err)
	}
	for name, body := range map[string]string{"Sign #1.TTF": "a font", "readme.txt": "words"} {
		if err := os.WriteFile(filepath.Join(fonts, name), []byte(body), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	if got := looseFonts(video.Path, t.TempDir()); len(got) != 0 {
		t.Errorf("with no subtitle file beside the video: %+v", got)
	}
	if err := os.WriteFile(strings.TrimSuffix(video.Path, ".mkv")+".ass", []byte(streamASS), 0o644); err != nil {
		t.Fatal(err)
	}
	code, out := h.call(t, "POST", "/api/stream/open?id=1&episode=1&source="+source, "")
	if code != http.StatusOK {
		t.Fatalf("open: %d %v", code, out)
	}
	var listed []any
	until(t, "the fonts", func() bool {
		_, answer := h.call(t, "GET", out["fontsUrl"].(string), "")
		listed, _ = answer["fonts"].([]any)
		return answer["ready"] == true
	})
	if len(listed) != 1 {
		t.Fatalf("fonts = %v, want the one beside the video", listed)
	}
	if code, _, body := h.fetch(t, "GET", listed[0].(map[string]any)["url"].(string)); code != http.StatusOK || string(body) != "a font" {
		t.Errorf("the font answered %d %q", code, body)
	}
}

func TestSubtitlesThatCannotShowAreNamed(t *testing.T) {
	info := &transcode.MediaInfo{Subtitles: []transcode.Stream{
		{Index: 2, Codec: "dvd_subtitle", Language: "eng"}, {Index: 3, Codec: "ass", Language: "ger"},
		{Index: 4, Codec: "hdmv_pgs_subtitle", Language: "fre"},
	}}
	if got := unshownSubtitles(info); !slices.Equal(got, []string{"eng"}) {
		t.Errorf("unshown = %v, want the DVD pictures only", got)
	}
}

func TestADelayAlertCarriesTheNewDate(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	seedShow(t, h, 7, 12)
	anime, episode, at := 7, 9, time.Now().Add(72*time.Hour).Unix()
	alerts := make(chan int64, 2)
	h.store.OnNotification(func(n store.Notification) {
		alert, _ := ReleaseAlert(t.Context(), h.store, n)
		alerts <- alert.NewDate
	})
	for payload, want := range map[string]int64{"nowAt": at, "wasAt": 0} {
		if _, err := h.store.AddNotification(t.Context(), store.Notification{Kind: store.NotifyDelay, AnimeID: &anime, Episode: &episode,
			Title: "Show · Episode 9 delayed", Body: "A new date is set", Payload: map[string]any{payload: at}}); err != nil {
			t.Fatal(err)
		}
		select {
		case got := <-alerts:
			if got != want {
				t.Errorf("%s: new date %d, want %d", payload, got, want)
			}
		case <-time.After(5 * time.Second):
			t.Fatal("no alert")
		}
	}
}
