package server

import (
	"context"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"yoru/internal/config"
	"yoru/internal/library"
	"yoru/internal/player"
	"yoru/internal/store"
	"yoru/internal/torrent"
	"yoru/internal/transcode"
)

func TestAnotherAppsLinkKeepsTheEpisode(t *testing.T) {
	h, stream := packHarness(t)
	h.server.engine = torrent.NewClient(strings.TrimSuffix(stream, "/torrents/1/stream/"))
	was := linkLinger
	linkLinger = 2 * time.Second
	t.Cleanup(func() { linkLinger = was })

	link := "/x/" + h.server.signGrant(grant{Source: stream + "0", Expires: time.Now().Add(time.Hour).Unix()}) + "/Show.mkv"
	if code, _, body := h.fetch(t, "GET", link); code != http.StatusOK || len(body) == 0 {
		t.Fatalf("the link answered %d, %d bytes", code, len(body))
	}
	h.server.leftEpisode(t.Context(), sessionID(1, 1), 1, 1)
	if !pinnedFiles(t, h)[0] {
		t.Fatal("a page that left let go of the episode another app still plays")
	}
	until(t, "the episode to be let go once the app is done", func() bool { return !pinnedFiles(t, h)[0] })
	if !pinnedFiles(t, h)[1] {
		t.Error("the other episode of the pack went too")
	}
}

func TestTheWindowsEpisodeStaysMarkedInASharedPack(t *testing.T) {
	h, stream := packHarness(t)
	ctx := t.Context()
	path := filepath.Join(t.TempDir(), "Show - 01.mkv")
	if err := os.WriteFile(path, []byte("x"), 0o644); err != nil {
		t.Fatal(err)
	}
	if _, err := h.store.ImportList(ctx, []store.Anime{{ID: 1, Romaji: "Show", Synonyms: "[]", Genres: "[]"}}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	if _, err := h.store.SaveLocalFiles(ctx, 1, []store.LocalFile{{Path: path, Size: 1, AnimeID: 1, Episode: 1, Confidence: 0.9}}); err != nil {
		t.Fatal(err)
	}
	window := openWindow{events: make(chan player.Event)}
	defer close(window.events)
	h.server.playback = library.NewPlayback(h.store, nil, torrent.NewClient(strings.TrimSuffix(stream, "/torrents/1/stream/")),
		window, t.TempDir(), quiet)
	if _, err := h.server.playback.Start(ctx, library.PlayRequest{AnimeID: 1, Episode: 1, External: true}); err != nil {
		t.Fatal(err)
	}
	if err := h.store.PinCache(ctx, "pack", 0, true); err != nil {
		t.Fatal(err)
	}
	other := sessionID(1, 2)
	if _, err := h.server.streams.Open(ctx, other, stream+"1"); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { h.server.streams.Close(other) })
	h.server.leftEpisode(ctx, sessionID(1, 1), 1, 1)
	if !pinnedFiles(t, h)[0] {
		t.Error("leaving the page unmarked the episode mpv still plays")
	}
}

func TestAFailedOpenDoesNotLeaveTheEpisodeMarked(t *testing.T) {
	was := openGrace
	openGrace = 50 * time.Millisecond
	t.Cleanup(func() { openGrace = was })
	h, stream := packHarness(t)
	working := h.server.streams
	ffmpeg, _ := ffmpegBinaries(t)
	h.server.streams = transcode.NewManager(ffmpeg, ffmpeg, t.TempDir(), "libx264", quiet)
	code, out := h.call(t, "POST", "/api/stream/open?id=1&episode=1&source="+url.QueryEscape(stream+"0"), "")
	if code < 400 || out["code"] == "no-transcoder" {
		t.Fatalf("a file nothing can read: %d %v", code, out)
	}
	until(t, "the episode that failed to open to be let go", func() bool { return !pinnedFiles(t, h)[0] })
	if got := pinnedFiles(t, h); !got[1] {
		t.Errorf("marked after episode 1 failed to open: %v, want only episode 2", got)
	}
	h.server.streams = working
	if _, err := h.server.streams.Open(t.Context(), sessionID(1, 2), stream+"1"); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { h.server.streams.Close(sessionID(1, 2)) })
	h.server.openFailed(t.Context(), sessionID(1, 2), 1, 2)
	if got := pinnedFiles(t, h); !got[1] {
		t.Error("a second device that failed to open unmarked the episode somebody watches")
	}
}

func TestGoingBackWhileItOpensLetsTheEpisodeGo(t *testing.T) {
	h, stream := packHarness(t)
	was := openGrace
	openGrace = 50 * time.Millisecond
	t.Cleanup(func() { openGrace = was })

	gone, cancel := context.WithCancel(t.Context())
	cancel()
	req := httptest.NewRequest("POST", "/api/stream/open?id=1&episode=1&source="+url.QueryEscape(stream+"0"), nil).WithContext(gone)
	req.RemoteAddr, req.Host = "127.0.0.1:12345", "127.0.0.1:4321"
	h.handler.ServeHTTP(httptest.NewRecorder(), req)
	until(t, "the episode nobody waits for to be let go", func() bool { return !pinnedFiles(t, h)[0] })

	h.server.playback.EnterStage(1, 2, library.Stage{})
	h.server.leftWhileOpening(sessionID(1, 2), 1, 2)
	if !pinnedFiles(t, h)[1] {
		t.Error("an episode another page is starting was let go")
	}
	h.server.playback.ClearStage(1, 2)
}

func TestOnlyTheOldStreamsHoldIsDropped(t *testing.T) {
	h, source := streamHarness(t)
	open := func(again string) map[string]any {
		t.Helper()
		code, out := h.call(t, "POST", "/api/stream/open?id=1&episode=1&again="+again+"&source="+source, "")
		if code != http.StatusOK {
			t.Fatalf("open: %d %v", code, out)
		}
		return out
	}
	first := open(sessionID(1, 1))
	open(sessionID(1, 1))
	session, ok := h.server.streams.Get(first["id"].(string))
	if !ok || session.Holders() != 2 {
		t.Fatalf("two devices came back after a restart: %d viewers, want 2", session.Holders())
	}
	open(first["key"].(string))
	if n := session.Holders(); n != 2 {
		t.Errorf("one of them opened the same stream again: %d viewers, want 2", n)
	}
	h.server.streams.Close(session.ID)
}

func TestAPieceOfAnOlderPictureAsksForAReload(t *testing.T) {
	h, source := streamHarness(t)
	code, opened := h.call(t, "POST", "/api/stream/open?id=1&episode=1&source="+source, "")
	if code != http.StatusOK {
		t.Fatalf("open: %d %v", code, opened)
	}
	base := "/api/stream/" + opened["id"].(string)
	if code, out := h.call(t, "GET", base+"/0.mp4?g=41", ""); code != http.StatusConflict || out["code"] != "reopen" {
		t.Errorf("a piece of a header that is gone: %d %v, want 409 reopen", code, out)
	}
	if code, _, body := h.fetch(t, "GET", base+"/0.mp4?g=0"); code != http.StatusOK || len(body) == 0 {
		t.Errorf("a piece of the current one: %d, %d bytes", code, len(body))
	}
}

func TestAnUnreadablePartIsToldApart(t *testing.T) {
	for _, err := range []error{transcode.ErrSourceLost, transcode.ErrCutOff} {
		rec := httptest.NewRecorder()
		if !unconvertible(rec, fmt.Errorf("segment 3: %w", err)) || rec.Code != http.StatusFailedDependency ||
			!strings.Contains(rec.Body.String(), `"code":"unreadable"`) {
			t.Errorf("%v: %d %s", err, rec.Code, rec.Body)
		}
	}
	if rec := httptest.NewRecorder(); unconvertible(rec, errors.New("something else")) {
		t.Error("any other error counts as unreadable")
	}
}

func TestAirPlayNamesEveryTrackOnce(t *testing.T) {
	session := &transcode.Session{Info: &transcode.MediaInfo{Subtitles: []transcode.Stream{
		{Index: 2, Codec: "ass", Language: "eng"}, {Index: 3, Codec: "ass", Language: "eng"}, {Index: 4, Codec: "ass", Language: "eng"},
	}}}
	master := airplayMaster(session, "")
	for _, name := range []string{`NAME="eng"`, `NAME="eng 2"`, `NAME="eng 3"`} {
		if strings.Count(master, name) != 1 {
			t.Errorf("%s is not there exactly once:\n%s", name, master)
		}
	}
}

func TestALineDrawnTwiceIsShownOnce(t *testing.T) {
	cue := "00:01.000 --> 00:02.000\nHello\n"
	got := string(joinCues([]byte("WEBVTT\n\n" + cue + "\n" + cue + "\n00:03.000 --> 00:04.000\nHello\n")))
	if strings.Count(got, "00:01.000") != 1 || strings.Count(got, "Hello") != 2 {
		t.Errorf("the TV gets:\n%s", got)
	}
}

func TestABrokenDownloadGoesOn(t *testing.T) {
	h, source := streamHarness(t)
	link := "/x/" + h.server.signGrant(grant{Source: source, Expires: time.Now().Add(time.Hour).Unix()}) + "/Show.mkv?download=1"
	whole := h.from(t, "192.168.1.60:5555", link, nil)
	mark := whole.Header.Get("Last-Modified")
	if whole.StatusCode != http.StatusOK || mark == "" {
		t.Fatalf("the file answered %d with no version mark", whole.StatusCode)
	}
	rest := h.from(t, "192.168.1.60:5555", link, http.Header{"Range": {"bytes=1000-"}, "If-Range": {mark}})
	if rest.StatusCode != http.StatusPartialContent {
		t.Errorf("the rest of the same file answered %d, want 206", rest.StatusCode)
	}
	old := time.Now().Add(-48 * time.Hour).UTC().Format(http.TimeFormat)
	if again := h.from(t, "192.168.1.60:5555", link, http.Header{"Range": {"bytes=1000-"}, "If-Range": {old}}); again.StatusCode != http.StatusOK {
		t.Errorf("the rest of another version answered %d, want the whole file", again.StatusCode)
	}
}

func TestAnEpisodeSavedOnAPhoneCountsFromItsOwnEnding(t *testing.T) {
	h := watchHarness(t)
	if err := h.store.SetSetting(t.Context(), "sync.progress_at", store.EndingThreshold); err != nil {
		t.Fatal(err)
	}
	send := func(episode int, ending string) int {
		t.Helper()
		code, body := h.call(t, "POST", "/api/saved/progress", fmt.Sprintf(
			`{"items":[{"animeId":1,"episode":%d,"position":1205,"duration":1440,"played":1200%s,"at":%d}]}`,
			episode, ending, time.Now().UnixMilli()))
		if code != http.StatusOK {
			t.Fatalf("%d %v", code, body)
		}
		watched, _ := body["watched"].([]any)
		return len(watched)
	}
	if n := send(2, ""); n != 0 {
		t.Errorf("without a known ending it counted at 1205 of 1440 s")
	}
	if n := send(3, `,"ending":1200`); n != 1 {
		t.Errorf("past the ending the phone knew: %d watched, want 1", n)
	}
}

func TestForgettingAMarkLetsTheFinderTryAgain(t *testing.T) {
	h := watchHarness(t)
	h.server.findMu.Lock()
	if h.server.findTried == nil {
		h.server.findTried = map[string]time.Time{}
	}
	h.server.findTried[sessionID(1, 1)] = time.Now()
	h.server.findTried[sessionID(1, 2)] = time.Now()
	h.server.findMu.Unlock()
	if code, out := h.call(t, "POST", "/api/episode/skips/forget", `{"animeId":1,"episode":1}`); code != http.StatusOK {
		t.Fatalf("forget: %d %v", code, out)
	}
	h.server.findMu.Lock()
	defer h.server.findMu.Unlock()
	if _, tried := h.server.findTried[sessionID(1, 1)]; tried {
		t.Error("the finder still waits an hour after the mark was forgotten")
	}
	if _, tried := h.server.findTried[sessionID(1, 2)]; !tried {
		t.Error("another episode's note went too")
	}
}

func TestAMissingToolIsAskedForAgain(t *testing.T) {
	ffmpeg, _ := ffmpegBinaries(t)
	tool := filepath.Join(t.TempDir(), filepath.Base(ffmpeg))
	var check toolCheck
	if check.has(tool, "-filters", "scale") {
		t.Fatal("a tool that isn't there has the filter")
	}
	raw, err := os.ReadFile(ffmpeg)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(tool, raw, 0o755); err != nil {
		t.Fatal(err)
	}
	if !check.has(tool, "-filters", "scale") {
		t.Error("just installed, and still taken as missing")
	}
}

func TestSubtitlesInTheirOwnFolderAreFound(t *testing.T) {
	dir := t.TempDir()
	os.Mkdir(filepath.Join(dir, "Subs"), 0o755)
	os.Mkdir(filepath.Join(dir, "Extras"), 0o755)
	for _, name := range []string{"Show - 01.mkv", "Show - 01.5.mkv", "Show - 01.5.ass", "Show - 01.2.srt", "Show - 01.en.ass",
		"Subs/Show - 01.fre.srt", "Subs/Show - 02.fre.srt", "Extras/Show - 01.ger.srt"} {
		if err := os.WriteFile(filepath.Join(dir, name), []byte("x"), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	var got []string
	for _, side := range sidecars(filepath.Join(dir, "Show - 01.mkv")) {
		rel, _ := filepath.Rel(dir, side.path)
		got = append(got, filepath.ToSlash(rel))
	}
	slices.Sort(got)
	want := []string{"Show - 01.2.srt", "Show - 01.en.ass", "Subs/Show - 01.fre.srt"}
	if !slices.Equal(got, want) {
		t.Errorf("episode 1 gets %v, want %v", got, want)
	}
}

func TestLongSubtitlesGoCompressed(t *testing.T) {
	long := streamASS + strings.Repeat("Dialogue: 0,0:00:07.00,0:00:08.00,Default,the same words again and again\n", 200)
	h, source := streamHarnessWith(t, long)
	code, opened := h.call(t, "POST", "/api/stream/open?id=1&episode=1&source="+source, "")
	if code != http.StatusOK {
		t.Fatalf("open: %d %v", code, opened)
	}
	index := opened["subtitles"].([]any)[0].(map[string]any)["index"]
	track := fmt.Sprintf("/api/stream/%s/subtitle/%v", opened["id"], index)
	_, _, plain := h.fetch(t, "GET", track)
	packed := h.from(t, "127.0.0.1:12345", track, http.Header{"Accept-Encoding": {"gzip"}})
	body, err := io.ReadAll(packed.Body)
	if err != nil || packed.Header.Get("Content-Encoding") != "gzip" || len(body)*2 > len(plain) {
		t.Fatalf("%q, %d bytes of %d, %v", packed.Header.Get("Content-Encoding"), len(body), len(plain), err)
	}
	if string(unpack(t, body)) != string(plain) {
		t.Error("the compressed track differs from the plain one")
	}
}

func TestASubtitleFileThatIsNotOneSaysSo(t *testing.T) {
	h, source := streamHarness(t)
	ffmpeg, _ := ffmpegBinaries(t)
	h.server.cfg.BinDir = filepath.Dir(ffmpeg)
	video, err := h.store.LocalEpisode(t.Context(), 1, 1)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(strings.TrimSuffix(video.Path, ".mkv")+".en.ass", []byte("<html>not found</html>"), 0o644); err != nil {
		t.Fatal(err)
	}
	code, opened := h.call(t, "POST", "/api/stream/open?id=1&episode=1&source="+source, "")
	if code != http.StatusOK {
		t.Fatalf("open: %d %v", code, opened)
	}
	code, out := h.call(t, "GET", fmt.Sprintf("/api/stream/%v/subtitle/%d", opened["id"], sidecarOffset), "")
	if code != http.StatusUnprocessableEntity || out["code"] != "bad-subtitle-file" || out["error"] != "This subtitle file can't be read." {
		t.Errorf("a web page named .ass: %d %v", code, out)
	}
}

func TestSubtitlesThatFailAreExplainedPlainly(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	rec := httptest.NewRecorder()
	h.server.subtitlesFailed(rec, "extract subtitle", errors.New("ffmpeg C:/Users/someone: exit status 1"))
	if rec.Code != http.StatusBadGateway || !strings.Contains(rec.Body.String(), "These subtitles couldn't be loaded.") ||
		strings.Contains(rec.Body.String(), "ffmpeg") {
		t.Errorf("%d %s", rec.Code, rec.Body)
	}
}

func TestPicturesOfAReplacedFileAreNotReused(t *testing.T) {
	h := newHarness(t, config.Config{CacheDir: t.TempDir()}, nil)
	path := filepath.Join(t.TempDir(), "Show - 01.mkv")
	if err := os.WriteFile(path, []byte("first"), 0o644); err != nil {
		t.Fatal(err)
	}
	session := &transcode.Session{ID: sessionID(1, 1), Source: path}
	first := h.server.thumbDir(t.Context(), session)
	if again := h.server.thumbDir(t.Context(), session); again != first {
		t.Errorf("the same file has two folders: %s, %s", first, again)
	}
	if err := os.WriteFile(path, []byte("a better version"), 0o644); err != nil {
		t.Fatal(err)
	}
	if second := h.server.thumbDir(t.Context(), session); second == first {
		t.Error("the new file gets the old one's pictures")
	}
}

type swapWhileSending struct {
	*httptest.ResponseRecorder
	swap func() error
	err  error
}

func (w *swapWhileSending) Write(b []byte) (int, error) {
	if w.swap != nil {
		w.err, w.swap = w.swap(), nil
	}
	return w.ResponseRecorder.Write(b)
}

func TestASlowPhoneDoesNotHoldThePreviewSheet(t *testing.T) {
	h, source := streamHarness(t)
	code, opened := h.call(t, "POST", "/api/stream/open?id=1&episode=1&source="+source, "")
	if code != http.StatusOK {
		t.Fatalf("open: %d %v", code, opened)
	}
	session, _ := h.server.streams.Get(opened["id"].(string))
	sheet := filepath.Join(h.server.thumbDir(t.Context(), session), "thumbs.jpg")
	for path, body := range map[string]string{sheet: "old pictures", sheet + ".new": "new pictures"} {
		if err := os.WriteFile(path, []byte(body), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	w := &swapWhileSending{ResponseRecorder: httptest.NewRecorder(), swap: func() error { return os.Rename(sheet+".new", sheet) }}
	req := httptest.NewRequest("GET", "/", nil)
	req.SetPathValue("id", session.ID)
	h.server.streamThumbSheet(w, req)
	if w.err != nil || w.Body.String() != "old pictures" {
		t.Errorf("replacing the sheet while it is sent: %v, sent %q", w.err, w.Body)
	}
}

func TestFontsKeepOneAddress(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	const address = "/api/font/0123456789abcdef0123456789abcdef01234567/Title.ttf"
	for _, body := range []string{"", "the font"} {
		dir := t.TempDir()
		if body != "" {
			if err := os.MkdirAll(filepath.Join(dir, "fonts"), 0o755); err != nil {
				t.Fatal(err)
			}
			if err := os.WriteFile(filepath.Join(dir, "fonts", "Title.ttf"), []byte(body), 0o644); err != nil {
				t.Fatal(err)
			}
		}
		h.server.fonts[dir] = []transcode.FontFile{{Name: "Title.ttf", URL: address}}
	}
	code, header, body := h.fetch(t, "GET", address)
	if code != http.StatusOK || string(body) != "the font" || !strings.Contains(header.Get("Cache-Control"), "immutable") {
		t.Errorf("%d %q %q", code, header.Get("Cache-Control"), body)
	}
	if code, _, _ := h.fetch(t, "GET", "/api/font/0123456789abcdef0123456789abcdef01234567/Other.ttf"); code != http.StatusNotFound {
		t.Errorf("a font no open episode has: %d, want 404", code)
	}
}

func TestSavedReadyFindsTheCopyBehindADeadReplacement(t *testing.T) {
	h := watchHarness(t)
	ctx := t.Context()
	for i, hash := range []string{strings.Repeat("a", 40), strings.Repeat("b", 40)} {
		if err := h.store.RecordTorrent(ctx, store.TorrentRecord{InfoHash: hash, EngineID: i + 1, Name: "Show - 03", AnimeID: 1,
			EpKey: "3", FileIndex: 0, FilePath: "3.mkv", TotalSize: 100}); err != nil {
			t.Fatal(err)
		}
	}
	if err := h.store.SetCacheBytes(ctx, strings.Repeat("a", 40), 0, 100, true); err != nil {
		t.Fatal(err)
	}
	if code, body := h.call(t, "GET", "/api/saved/ready?anime=1&episode=3", ""); code != http.StatusOK || body["ready"] != true {
		t.Errorf("a whole copy is on the PC: %d %v", code, body)
	}
}

func TestATVAwayFromHomeKeepsTheChosenQuality(t *testing.T) {
	h, source := streamHarness(t)
	for key, value := range map[string]string{"playback.autonext": "true", "playback.still_watching": "3"} {
		if err := h.store.SetAnimePref(t.Context(), 1, key, value); err != nil {
			t.Fatal(err)
		}
	}
	code, opened := h.call(t, "POST", "/api/stream/open?id=1&episode=1&quality=480&source="+source, "")
	if code != http.StatusOK {
		t.Fatalf("open: %d %v", code, opened)
	}
	cast := func(addr string) string {
		t.Helper()
		req := httptest.NewRequest("POST", "/?sub=eng", nil)
		req.SetPathValue("id", opened["id"].(string))
		req.RemoteAddr = addr
		rec := httptest.NewRecorder()
		h.server.castLink(rec, req)
		if rec.Code != http.StatusOK {
			t.Fatalf("cast: %d %s", rec.Code, rec.Body)
		}
		_, rest, _ := strings.Cut(rec.Body.String(), `"queue":[`)
		_, rest, found := strings.Cut(rest, "/c/")
		token, _, _ := strings.Cut(rest, "/")
		g, ok := h.server.openGrant(token, time.Now())
		if !found || !ok {
			t.Fatalf("no queued episode in %s", rec.Body)
		}
		return g.Quality
	}
	t.Cleanup(func() { h.server.streams.Close(sessionID(1, 1) + "-cast") })
	if got := cast("203.0.113.5:4000"); got != "480" {
		t.Errorf("away from home the next episode goes in quality %q, want 480", got)
	}
	if got := cast("192.168.1.50:4000"); got != "" {
		t.Errorf("at home the next episode goes in quality %q, want the original", got)
	}
}

func TestPictureSubtitlesThatCannotBeDrawnAreNotPromisedAsText(t *testing.T) {
	if note := notDrawn("hdmv_pgs_subtitle"); strings.Contains(note, "go as text") || !strings.Contains(note, "The TV can't show these subtitles") {
		t.Errorf("picture subtitles: %q", note)
	}
	if note := notDrawn("ass"); !strings.Contains(note, "go as text") {
		t.Errorf("text subtitles: %q", note)
	}
}

func TestTheTVsNextEpisodeFindsUnnamedSubtitles(t *testing.T) {
	h := watchHarness(t)
	ctx := t.Context()
	file := func(audio string, subs ...transcode.Stream) *transcode.Session {
		return &transcode.Session{Info: &transcode.MediaInfo{Audio: []transcode.Stream{{Language: audio}}, Subtitles: subs}}
	}
	sub := func(index int, language, title string) transcode.Stream {
		return transcode.Stream{Index: index, Codec: "ass", Language: language, Title: title}
	}
	for _, c := range []struct {
		name    string
		session *transcode.Session
		lang    string
		want    int
		ok      bool
	}{
		{"no names at all", file("jpn", sub(2, "", "")), "und", 2, true},
		{"English asked, unnamed track", file("jpn", sub(2, "", "")), "eng", 2, true},
		{"French asked, English track", file("jpn", sub(2, "eng", "")), "fre", 0, false},
		{"unnamed before, named now", file("jpn", sub(2, "eng", "")), "und", 2, true},
		{"nothing chosen by hand", file("jpn", sub(2, "eng", ""), sub(3, "fre", "")), "auto", 2, true},
		{"nothing chosen, English sound", file("eng", sub(2, "eng", "Full")), "auto", 0, false},
	} {
		got, ok := h.server.tvTrack(ctx, c.session, textTracks(c.session), 1, c.lang)
		if got != c.want || ok != c.ok {
			t.Errorf("%s: track %d, %v; want %d, %v", c.name, got, ok, c.want, c.ok)
		}
	}
}

func TestTheTVsNextEpisodeIsDrawnInToo(t *testing.T) {
	h, _ := streamHarnessWith(t, boxASS)
	ffmpeg, _ := ffmpegBinaries(t)
	h.server.cfg.BinDir = filepath.Dir(ffmpeg)
	if !h.server.canDrawSubtitles() {
		t.Skip("this ffmpeg has no subtitles filter")
	}
	h.server.playback = library.NewPlayback(h.store, nil, nil, nil, t.TempDir(), quiet)
	if err := h.store.SetSetting(t.Context(), "cast.burn_subtitles", "true"); err != nil {
		t.Fatal(err)
	}
	root := "/c/" + h.server.signGrant(grant{Source: castEpisodePrefix + "1-1:eng", Expires: time.Now().Add(time.Hour).Unix()})
	if code, _, body := h.fetch(t, "GET", root+"/playlist.m3u8"); code != http.StatusOK {
		t.Fatalf("the queued episode answered %d: %s", code, body)
	}
	id := h.server.tvOpens[tvKey(1, 1, "eng", "")].id
	t.Cleanup(func() { h.server.streams.Close(id) })
	session, ok := h.server.streams.Get(id)
	if !ok || !session.Burned() {
		t.Fatalf("the TV plays %s, want the subtitles drawn in", id)
	}
	if code, _, vtt := h.fetch(t, "GET", root+"/sub-auto.vtt"); code != http.StatusOK || string(vtt) != "WEBVTT\n" {
		t.Errorf("the lines are drawn in and sent as text too: %d %q", code, vtt)
	}
}

func TestAShortOnTheTVIsCountedAtItsEnd(t *testing.T) {
	h := watchHarness(t)
	session := &transcode.Session{ID: sessionID(1, 1), Info: &transcode.MediaInfo{Duration: 180}, Segments: 30}
	seen := func(ago time.Duration) {
		now := time.Now()
		h.server.tvMu.Lock()
		defer h.server.tvMu.Unlock()
		h.server.tvSeen[sessionID(1, 1)] = &tvWatch{at: 148, savedAt: now.Add(-3 * time.Second), began: now.Add(-ago)}
	}
	seen(20 * time.Second)
	if _, ends := h.server.tvEnds(sessionID(1, 1), 180, time.Now()); ends {
		t.Error("a TV that loaded everything within 20 s counts as at the end")
	}
	if _, err := h.store.SavePlayback(t.Context(), store.PlaybackState{AnimeID: 1, EpKey: "1", Position: 148, Duration: 180, Played: 148}); err != nil {
		t.Fatal(err)
	}
	seen(175 * time.Second)
	h.server.noteTV(session, 29)
	until(t, "the short to count as watched", func() bool {
		done, err := h.store.WatchedEpisodes(t.Context(), 1)
		return err == nil && done[1]
	})
	if _, ends := h.server.tvEnds(sessionID(1, 1), 180, time.Now()); ends {
		t.Error("the end was counted twice")
	}
}

func TestTheTVGoesOnAfterASoundChange(t *testing.T) {
	h, source := streamHarness(t)
	code, opened := h.call(t, "POST", "/api/stream/open?id=1&episode=1&source="+source, "")
	if code != http.StatusOK {
		t.Fatalf("open: %d %v", code, opened)
	}
	id := opened["id"].(string)
	session, _ := h.server.streams.Get(id)
	t.Cleanup(func() { h.server.streams.Close(id) })
	root := "/c/" + h.server.signGrant(grant{Source: castPrefix + id, Expires: time.Now().Add(time.Hour).Unix()})
	for _, file := range []string{"/init.mp4", "/0.mp4"} {
		if code, _, _ := h.fetch(t, "GET", root+file); code != http.StatusOK {
			t.Fatalf("the TV's %s: %d", file, code)
		}
	}
	before := session.Generation()
	session.SetAudioTrack(1)
	if session.Generation() == before {
		t.Fatal("the other track kept the header, so this checks nothing")
	}
	if code, _, body := h.fetch(t, "GET", root+"/1.mp4"); code != http.StatusOK || len(body) == 0 {
		t.Errorf("the next piece after a sound change: %d, want it to play on", code)
	}
}

func TestReopeningWithOtherSoundLeavesTheOtherViewerAlone(t *testing.T) {
	h, source := streamHarness(t)
	open := func(extra string) string {
		t.Helper()
		code, out := h.call(t, "POST", "/api/stream/open?id=1&episode=1&source="+source+extra, "")
		if code != http.StatusOK {
			t.Fatalf("open: %d %v", code, out)
		}
		return out["id"].(string)
	}
	shared := open("&track=0")
	open("&track=0")
	session, _ := h.server.streams.Get(shared)
	session.SetAudioTrack(1)
	own := open("&track=0&again=" + session.Key)
	t.Cleanup(func() { h.server.streams.Close(own); h.server.streams.Close(shared) })
	if own == shared {
		t.Fatal("the two share a stream with different sound")
	}
	h.server.letGo(shared)
	if left, ok := h.server.streams.Get(shared); !ok || left.Holders() != 1 || left.AudioTrack() != 1 {
		t.Errorf("the other viewer's stream: open %v, want one viewer on track 1", ok)
	}
}
