package server

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"golang.org/x/text/encoding/japanese"
	"golang.org/x/text/encoding/unicode"

	"yoru/internal/config"
	"yoru/internal/library"
	"yoru/internal/store"
	"yoru/internal/torrent"
	"yoru/internal/transcode"
)

const episodeBytes = "0123456789abcdef"

type watchEngine struct {
	url    string
	mu     sync.Mutex
	calls  []string
	loaded atomic.Int64
}

func (e *watchEngine) did(call string) bool {
	e.mu.Lock()
	defer e.mu.Unlock()
	for _, c := range e.calls {
		if c == call {
			return true
		}
	}
	return false
}

func watchHarnessWith(t *testing.T) (*harness, *watchEngine) {
	t.Helper()
	eng := &watchEngine{}
	eng.loaded.Store(8)
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Method == http.MethodPost {
			eng.mu.Lock()
			eng.calls = append(eng.calls, r.URL.Path)
			eng.mu.Unlock()
		}
		switch {
		case r.URL.Path == "/torrents":
			io.WriteString(w, `{"torrents":[{"id":1,"info_hash":"held","name":"held"},
				{"id":2,"info_hash":"other","name":"other"}]}`)
		case strings.HasSuffix(r.URL.Path, "/ranges"):
			fmt.Fprintf(w, `{"length":16,"ranges":[{"from":0,"to":%d}]}`, eng.loaded.Load())
		case r.URL.Path == "/torrents/1/stream/0":
			http.ServeContent(w, r, "x.mkv", time.Time{}, strings.NewReader(episodeBytes))
		default:
			io.WriteString(w, `{"state":"live","total_bytes":16,"progress_bytes":8}`)
		}
	}))
	t.Cleanup(srv.Close)
	eng.url = srv.URL + "/torrents/1/stream/0"

	log := slog.New(slog.DiscardHandler)
	cache := t.TempDir()
	client := torrent.NewClient(srv.URL)
	h := newHarness(t, config.Config{CacheDir: cache}, nil, func(d *Deps) {
		d.Playback = library.NewPlayback(d.Store, nil, client, nil, cache, log)
	})
	h.server.token = "s3cret"
	h.server.cache = library.NewCache(h.store, client, cache, log)
	h.server.streams = transcode.NewManager("no-ffmpeg", "no-ffprobe", cache, "libx264", log)
	h.server.streams.OnIdle(h.server.SessionIdle)
	h.server.subtitles = transcode.NewSubtitles("no-ffmpeg")
	h.server.downloader = library.NewDownloader(h.store, library.NewPrefetcher(h.store, nil, nil, log), nil, log)
	ctx := t.Context()
	episodes := 12
	if _, err := h.store.ImportList(ctx, []store.Anime{
		{ID: 1, Romaji: "Show", Synonyms: "[]", Genres: "[]", Episodes: &episodes},
		{ID: 2, Romaji: "Other", Synonyms: "[]", Genres: "[]", Episodes: &episodes},
	}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	if err := h.store.SetSetting(ctx, "cache.prefetch_full", "false"); err != nil {
		t.Fatal(err)
	}
	for i, hash := range []string{"held", "other"} {
		if err := h.store.RecordTorrent(ctx, store.TorrentRecord{InfoHash: hash, EngineID: i + 1, Name: hash,
			AnimeID: i + 1, EpKey: "1", FilePath: "Show - 01.mkv", TotalSize: 16}); err != nil {
			t.Fatal(err)
		}
		if err := h.store.SetCacheBytes(ctx, hash, 0, 8, false); err != nil {
			t.Fatal(err)
		}
	}
	return h, eng
}

func (h *harness) ownFile(t *testing.T, dir string) string {
	t.Helper()
	file := filepath.Join(dir, "Show - 01.mkv")
	if err := os.WriteFile(file, []byte(episodeBytes), 0o644); err != nil {
		t.Fatal(err)
	}
	if _, err := h.store.SaveLocalFiles(t.Context(), 1, []store.LocalFile{
		{Path: file, Size: 16, AnimeID: 1, Episode: 1, Season: 1, Confidence: 1},
	}); err != nil {
		t.Fatal(err)
	}
	files, err := h.store.LocalFiles(t.Context(), 1, false, store.Paging{Page: 1, PerPage: 10})
	if err != nil || len(files.Items) != 1 {
		t.Fatalf("library files: %+v, %v", files.Items, err)
	}
	return fmt.Sprintf("/api/local/%d/stream", files.Items[0].ID)
}

func watchBody(source, media string) string {
	if media != "" {
		media = `,"media":` + media
	}
	return fmt.Sprintf(`{"animeId":1,"episode":1,"source":%q%s}`, source, media)
}

func (h *harness) watch(t *testing.T, source string) map[string]any {
	t.Helper()
	code, out := h.call(t, "POST", "/api/watch/open", watchBody(source, ""))
	if code != http.StatusOK {
		t.Fatalf("open answered %d: %v", code, out)
	}
	return out
}

func (h *harness) pinned(t *testing.T, hash string) bool {
	t.Helper()
	entries, err := h.store.CacheEntries(t.Context())
	if err != nil {
		t.Fatal(err)
	}
	for _, e := range entries {
		if e.InfoHash == hash {
			return e.Pinned
		}
	}
	return false
}

func TestAnOwnFileIsWatchedWithoutConversion(t *testing.T) {
	h, _ := watchHarnessWith(t)
	dir := t.TempDir()
	source := h.ownFile(t, dir)
	text := "1\n00:00:01,000 --> 00:00:02,000\nこんにちは\n"
	jis, _ := japanese.ShiftJIS.NewEncoder().String(text)
	wide, _ := unicode.UTF16(unicode.LittleEndian, unicode.UseBOM).NewEncoder().String(text)
	for name, body := range map[string]string{"Show - 01.ja.srt": jis, "Show - 01.en.srt": wide} {
		if err := os.WriteFile(filepath.Join(dir, name), []byte(body), 0o644); err != nil {
			t.Fatal(err)
		}
	}

	out := h.watch(t, source)
	id := out["id"].(string)
	if out["url"] != "http://127.0.0.1:4321"+source || out["path"] != filepath.Join(dir, "Show - 01.mkv") ||
		out["complete"] != true {
		t.Errorf("opened as %v", out)
	}
	if h.server.downloader.Watching() {
		t.Error("a file on disk holds the downloads")
	}
	tracks := out["subtitles"].([]any)
	if len(tracks) != 2 {
		t.Fatalf("subtitle files %v", tracks)
	}
	for _, raw := range tracks {
		track := raw.(map[string]any)
		code, _, got := h.fetch(t, "GET", track["url"].(string))
		if code != http.StatusOK || string(got) != text || track["codec"] != "subrip" {
			t.Errorf("%v: %d %q", track, code, got)
		}
	}

	for _, route := range []string{"GET /playlist.m3u8", "GET /init.mp4", "GET /0.mp4", "POST /cast", "POST /sound"} {
		verb, path, _ := strings.Cut(route, " ")
		code, body := h.call(t, verb, "/api/stream/"+id+path, "")
		if code != http.StatusConflict || body["code"] != "watch-only" {
			t.Errorf("%s converts: %d %v", route, code, body)
		}
	}

	skips := func() string {
		_, _, raw := h.fetch(t, "GET", "/api/episode/skips?anime=1&episode=1&duration=1400")
		return string(raw)
	}
	if strings.Contains(skips(), "chapters") {
		t.Error("chapters before the client said which")
	}
	code, body := h.call(t, "PUT", "/api/watch/"+id+"/media", `{"duration":1400,"width":1920,"height":1080,
		"chapters":[{"title":"Opening","start":60,"end":150},{"title":"Part A","start":150,"end":700}]}`)
	if code != http.StatusOK {
		t.Fatalf("media: %d %v", code, body)
	}
	got := skips()
	if !strings.Contains(got, `"kind":"op","start":60,"end":150`) || !strings.Contains(got, `"chapters"`) {
		t.Errorf("skips %s", got)
	}
	base := "/api/stream/" + id
	if code, body := h.call(t, "GET", base+"/health", ""); code != http.StatusOK || body["complete"] != true {
		t.Errorf("health %d %v", code, body)
	}
	if _, body := h.call(t, "GET", base+"/loaded", ""); fmt.Sprint(body["ranges"]) != "[[0 1400]]" {
		t.Errorf("loaded %v", body)
	}
	if code, body := h.call(t, "DELETE", base, ""); code != http.StatusOK || body["closed"] != true {
		t.Errorf("close %d %v", code, body)
	}
	for method, path := range map[string]string{"GET": base + "/health", "PUT": "/api/watch/" + id + "/media"} {
		if code, _ := h.call(t, method, path, `{"duration":1400}`); code != http.StatusNotFound {
			t.Errorf("%s after leaving: %d", path, code)
		}
	}
}

func TestWatchingADownloadPinsHoldsAndLetsGo(t *testing.T) {
	for how, leave := range map[string]func(h *harness, id string){
		"closed": func(h *harness, id string) { h.call(t, "DELETE", "/api/stream/"+id, "") },
		"died": func(h *harness, id string) {
			h.server.streams.Close(id)
			h.server.SessionIdle(id)
		},
	} {
		t.Run(how, func(t *testing.T) {
			h, eng := watchHarnessWith(t)
			out := h.watch(t, eng.url)
			id := out["id"].(string)
			if out["url"] != eng.url || out["complete"] != false || out["path"] != nil {
				t.Errorf("opened as %v", out)
			}
			held := h.server.downloader.Watching
			if !h.pinned(t, "held") || !held() || !eng.did("/torrents/2/pause") {
				t.Fatalf("pinned %v, held back %v, calls %v", h.pinned(t, "held"), held(), eng.calls)
			}
			if _, opening := h.server.playback.Stage(1, 1); opening {
				t.Error("the episode still counts as opening")
			}

			h.call(t, "PUT", "/api/watch/"+id+"/media", `{"duration":100}`)
			if code, body := h.call(t, "GET", "/api/stream/"+id+"/loaded", ""); code != http.StatusOK ||
				fmt.Sprint(body["ranges"]) != "[[0 50]]" || body["length"] != 16.0 ||
				fmt.Sprint(body["bytes"]) != "[map[from:0 to:8]]" {
				t.Errorf("loaded %d %v", code, body)
			}
			if code, body := h.call(t, "GET", "/api/stream/"+id+"/health", ""); code != http.StatusOK ||
				body["percent"] != 50.0 || body["complete"] != false || body["needed"].(float64) <= 0 {
				t.Errorf("health %d %v", code, body)
			}
			if hash, file, ok := h.server.DownloadBehind(t.Context(), id); !ok || hash != "held" || file != 0 {
				t.Errorf("the download behind it is %s %d %v", hash, file, ok)
			}

			leave(h, id)
			if h.pinned(t, "held") || held() || !eng.did("/torrents/1/pause") {
				t.Errorf("after leaving: pinned %v, held back %v, calls %v", h.pinned(t, "held"), held(), eng.calls)
			}
		})
	}
}

func TestADownloadThatArrivesIsReadFromDisk(t *testing.T) {
	h, eng := watchHarnessWith(t)
	file := filepath.Join(h.server.cfg.CacheDir, "held", "Show - 01.mkv")
	os.MkdirAll(filepath.Dir(file), 0o755)
	if err := os.WriteFile(file, []byte(episodeBytes), 0o644); err != nil {
		t.Fatal(err)
	}
	out := h.watch(t, eng.url)
	id := out["id"].(string)
	if out["path"] != nil || h.server.watchedArrived(t.Context(), id) {
		t.Error("half a file counts as whole")
	}
	h.call(t, "DELETE", "/api/stream/"+id, "")
	h.store.SetCacheBytes(t.Context(), "held", 0, 16, true)
	out = h.watch(t, eng.url)
	if out["path"] != file || out["complete"] != true || !h.server.watchedArrived(t.Context(), out["id"].(string)) {
		t.Errorf("opened as %v", out)
	}
	if h.server.downloader.Watching() {
		t.Error("a whole file holds the other downloads")
	}
}

func TestTwoPeopleWatchingLetGoOneByOne(t *testing.T) {
	h, eng := watchHarnessWith(t)
	first, second := h.watch(t, eng.url)["id"].(string), h.watch(t, eng.url)["id"].(string)
	if first == second {
		t.Fatal("two watchers share one session")
	}
	h.call(t, "DELETE", "/api/stream/"+first, "")
	if !h.pinned(t, "held") || !h.server.downloader.Watching() || eng.did("/torrents/1/pause") {
		t.Error("the first to leave took the episode away from the second")
	}
	h.call(t, "DELETE", "/api/stream/"+second, "")
	if h.pinned(t, "held") || h.server.downloader.Watching() {
		t.Error("nobody watches, yet the episode is held")
	}
}

func TestAnotherDeviceWatchesThroughALink(t *testing.T) {
	h, eng := watchHarnessWith(t)
	source := h.ownFile(t, t.TempDir())
	for name, asked := range map[string]string{"download": eng.url, "own file": source} {
		open := func(token string) (int, map[string]any) {
			req := httptest.NewRequest("POST", "/api/watch/open", strings.NewReader(watchBody(asked, "")))
			req.Host, req.RemoteAddr = "192.168.1.10:4321", "192.168.1.50:5555"
			req.Header.Set("Authorization", "Bearer "+token)
			rec := httptest.NewRecorder()
			h.handler.ServeHTTP(rec, req)
			var out map[string]any
			json.NewDecoder(rec.Body).Decode(&out)
			return rec.Code, out
		}
		if code, _ := open("wrong"); code != http.StatusUnauthorized {
			t.Errorf("%s without the token: %d", name, code)
		}
		code, out := open("s3cret")
		if code != http.StatusOK || out["path"] != nil {
			t.Fatalf("%s: %d %v", name, code, out)
		}
		link, _ := url.Parse(out["url"].(string))
		if link.Host != "192.168.1.10:4321" || !strings.HasPrefix(link.Path, "/x/") ||
			!strings.HasSuffix(link.Path, "/Show - 01.mkv") {
			t.Fatalf("%s: link %s", name, link)
		}
		read := func() (int, string) {
			res := h.from(t, "192.168.1.50:5555", link.EscapedPath(), http.Header{"Range": {"bytes=4-7"}})
			body, _ := io.ReadAll(res.Body)
			return res.StatusCode, string(body)
		}
		if code, body := read(); code != http.StatusPartialContent || body != "4567" {
			t.Errorf("%s: %d %q", name, code, body)
		}
		if reading := h.server.linkSources(); len(reading) != 0 {
			t.Errorf("%s: the watcher's own link keeps %v in use after it leaves", name, reading)
		}
		h.call(t, "DELETE", "/api/stream/"+out["id"].(string), "")
		if code, _ := read(); code != http.StatusGone {
			t.Errorf("%s after leaving: %d, want 410", name, code)
		}
	}
	_, out := h.call(t, "POST", "/api/watch/open", watchBody(eng.url, ""))
	link := h.server.signGrant(grant{Source: watchPrefix + out["id"].(string), Expires: 1 << 40})
	h.host(t, "POST", "/api/access/rotate", "")
	if res := h.from(t, "192.168.1.50:5555", "/x/"+link+"/a.mkv", nil); res.StatusCode != http.StatusForbidden {
		t.Errorf("after a pairing reset: %d, want 403", res.StatusCode)
	}
}

func TestWatchOpenRefusesWhatItCannotPlay(t *testing.T) {
	h, eng := watchHarnessWith(t)
	dir := t.TempDir()
	source := h.ownFile(t, dir)
	engine := strings.TrimSuffix(eng.url, "/torrents/1/stream/0")
	for body, want := range map[string]int{
		`{`: http.StatusBadRequest,
		`{"episode":1,"source":"` + source + `"}`:  http.StatusBadRequest,
		watchBody("", ""):                          http.StatusBadRequest,
		watchBody("http://example.com/a.mkv", ""):  http.StatusBadRequest,
		watchBody(engine+"/torrents", ""):          http.StatusBadRequest,
		watchBody("/api/local/999/stream", ""):     http.StatusBadRequest,
		watchBody(filepath.Join(dir, "a.mkv"), ""): http.StatusBadRequest,
		watchBody(source, `{"duration":0}`):        http.StatusBadRequest,
		watchBody(source, `{"duration":1e9}`):      http.StatusBadRequest,
	} {
		if code, out := h.call(t, "POST", "/api/watch/open", body); code != want {
			t.Errorf("%s: %d %v, want %d", body, code, out, want)
		}
	}
	os.Remove(filepath.Join(dir, "Show - 01.mkv"))
	code, out := h.call(t, "POST", "/api/watch/open", watchBody(source, ""))
	if code != http.StatusNotFound || out["code"] != "file-away" {
		t.Errorf("a file that is gone: %d %v", code, out)
	}
	if n := len(h.server.streams.Sources()); n != 0 {
		t.Errorf("%d sessions left behind", n)
	}
}

func TestAWatcherWhoCancelsWhileOpeningHoldsNothing(t *testing.T) {
	was := openGrace
	openGrace = 0
	t.Cleanup(func() { openGrace = was })
	h, eng := watchHarnessWith(t)
	ctx, cancel := context.WithCancel(t.Context())
	cancel()
	req := httptest.NewRequest("POST", "/api/watch/open", strings.NewReader(watchBody(eng.url, ""))).WithContext(ctx)
	req.Host, req.RemoteAddr = "127.0.0.1:4321", "127.0.0.1:5555"
	h.handler.ServeHTTP(httptest.NewRecorder(), req)
	if len(h.server.streams.Sources()) != 0 || h.server.downloader.Watching() {
		t.Error("an open nobody waited for is still there")
	}
}

func TestAWatcherGetsPreviewsAndTheFontsBesideAFile(t *testing.T) {
	h, source := streamHarness(t)
	ffmpeg, _ := ffmpegBinaries(t)
	h.server.thumbs = transcode.NewThumbnails(t.Context(), ffmpeg, quiet)
	episode := h.watch(t, source)["path"].(string)
	stem := strings.TrimSuffix(episode, ".mkv")
	fonts := filepath.Join(filepath.Dir(episode), "fonts")
	os.Mkdir(fonts, 0o755)
	for file, body := range map[string]string{stem + ".en.ass": streamASS, filepath.Join(fonts, "Sign.ttf"): "font"} {
		if err := os.WriteFile(file, []byte(body), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	out := h.watch(t, source)
	base := "/api/stream/" + out["id"].(string)
	until := func(target string) map[string]any {
		for end := time.Now().Add(20 * time.Second); time.Now().Before(end); time.Sleep(100 * time.Millisecond) {
			if _, body := h.call(t, "GET", target, ""); body["ready"] == true && body["partial"] == nil {
				return body
			}
		}
		t.Fatalf("%s was never ready", target)
		return nil
	}
	found := until(out["fontsUrl"].(string))["fonts"].([]any)
	if len(found) != 1 {
		t.Fatalf("fonts %v", found)
	}
	font := found[0].(map[string]any)["url"].(string)
	if code, _, body := h.fetch(t, "GET", font); code != http.StatusOK || string(body) != "font" {
		t.Errorf("font: %d %q", code, body)
	}
	if _, body := h.call(t, "GET", base+"/thumbnails", ""); body["ready"] != false || body["count"] != 0.0 {
		t.Errorf("previews before the length is known: %v", body)
	}
	h.call(t, "PUT", "/api/watch/"+out["id"].(string)+"/media", `{"duration":20,"width":320,"height":240}`)
	if sheet := until(base + "/thumbnails"); sheet["count"] != 10.0 || sheet["height"] != 120.0 {
		t.Errorf("previews %v", sheet)
	}
	code, _, sheet := h.fetch(t, "GET", base+"/thumbs.jpg")
	if code != http.StatusOK || !strings.HasPrefix(string(sheet), "\xff\xd8") {
		t.Errorf("preview sheet: %d, %d bytes", code, len(sheet))
	}
}

func TestThePageStillConvertsBesideAWatcher(t *testing.T) {
	h, source := streamHarness(t)
	watching := h.watch(t, source)["id"].(string)
	t.Cleanup(func() { h.server.streams.Close(watching) })
	code, out := h.call(t, "POST", "/api/stream/open?id=1&episode=1&source="+source, "")
	if code != http.StatusOK || out["id"] != sessionID(1, 1) || out["duration"].(float64) < 19 ||
		len(out["audio"].([]any)) != 2 {
		t.Fatalf("the page's stream: %d %v", code, out)
	}
	code, _, playlist := h.fetch(t, "GET", out["playlist"].(string))
	if code != http.StatusOK || !strings.Contains(string(playlist), "0.mp4") {
		t.Errorf("playlist: %d %s", code, playlist)
	}
}
