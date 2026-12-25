package server

import (
	"context"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"yoru/internal/certs"
	"yoru/internal/config"
	"yoru/internal/db"
	"yoru/internal/jimaku"
	"yoru/internal/library"
	"yoru/internal/player"
	"yoru/internal/skipfind"
	"yoru/internal/store"
	"yoru/internal/torrent"
	"yoru/internal/transcode"
)

func TestSnappingNeverShrinksASpanAway(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	chapters := []transcode.Chapter{{Start: 0}, {Start: 100}, {Start: 200}}
	for _, c := range []struct{ start, end, wantStart, wantEnd float64 }{
		{101, 199, 100, 200},
		{99, 106, 100, 106},
		{98.5, 101.5, 98.5, 101.5},
		{99, 104.2, 99, 104.2},
		{300, 390, 300, 390},
	} {
		r := player.SkipRange{Kind: "op", Start: c.start, End: c.end}
		h.server.snapEdges(t.Context(), "", chapters, &r)
		if r.Start != c.wantStart || r.End != c.wantEnd {
			t.Errorf("%v-%v became %v-%v, want %v-%v", c.start, c.end, r.Start, r.End, c.wantStart, c.wantEnd)
		}
	}
}

func TestAFullBackupRestores(t *testing.T) {
	cfg := config.Config{}.WithDataDir(t.TempDir())
	relaunched := make(chan struct{}, 4)
	h := newHarness(t, cfg, nil, func(d *Deps) { d.Relaunch = func() { relaunched <- struct{}{} } })
	if err := h.store.SetSetting(t.Context(), "display.speed", "mbs"); err != nil {
		t.Fatal(err)
	}
	send := func(method string, body io.Reader) *httptest.ResponseRecorder {
		req := httptest.NewRequest(method, "/api/backup/full", body)
		req.RemoteAddr, req.Host = "127.0.0.1:5555", "127.0.0.1:4321"
		rec := httptest.NewRecorder()
		h.handler.ServeHTTP(rec, req)
		return rec
	}
	backup := send("GET", nil)
	if backup.Code != http.StatusOK {
		t.Fatalf("backup: %d %s", backup.Code, backup.Body)
	}
	if rec := send("POST", backup.Body); rec.Code != http.StatusOK || !strings.Contains(rec.Body.String(), `"restart":true`) {
		t.Fatalf("restore: %d %s", rec.Code, rec.Body)
	}
	pending := db.RestorePath(cfg.DatabasePath())
	if err := db.CheckBackup(pending); err != nil {
		t.Fatalf("the file waiting for the restart: %v", err)
	}
	restored, err := db.Open(pending)
	if err != nil {
		t.Fatal(err)
	}
	defer restored.Close()
	if got, err := store.New(restored).Setting(t.Context(), "display.speed"); err != nil || got != "mbs" {
		t.Errorf("the restored setting is %q, %v", got, err)
	}
	select {
	case <-relaunched:
	case <-time.After(10 * time.Second):
		t.Fatal("Yoru was not restarted")
	}
	if len(relaunched) != 0 {
		t.Error("restarted more than once")
	}
}

func TestTheEndingIsTakenFromTheMostTrustedSource(t *testing.T) {
	h := watchHarness(t)
	ctx := t.Context()
	at := func() float64 { return h.server.endingFor(ctx, 1, 1, 1440) }
	save := func(source string, start float64) {
		if err := h.store.SaveOwnSkip(ctx, 1, 1, player.SkipRange{Kind: "ed", Start: start, End: start + 90, Source: source}); err != nil {
			t.Fatal(err)
		}
	}
	save("found", 1200)
	if got := at(); got != 0 {
		t.Errorf("ending %v while progress does not follow it", got)
	}
	if err := h.store.SetSetting(ctx, "sync.progress_at", store.EndingThreshold); err != nil {
		t.Fatal(err)
	}
	if got := at(); got != 1200 {
		t.Errorf("ending %v, want the found one", got)
	}
	save("marked", 1300)
	if got := at(); got != 1300 {
		t.Errorf("ending %v, want the marked one over the found one", got)
	}
}

func TestWhatHoldsTheQueueWhileWatching(t *testing.T) {
	h, _ := downloadsHarness(t)
	ctx := t.Context()
	session := &transcode.Session{ID: sessionID(1, 2), Source: "http://127.0.0.1:1/torrents/1/stream/0"}
	if !h.server.holdWhileWatching(ctx, &transcode.Session{ID: sessionID(1, 2), Source: "/api/local/1/stream"}) == false {
		t.Error("an episode on disk holds the queue")
	}
	if h.server.holdWhileWatching(ctx, session) {
		t.Error("a source with no download behind it holds the queue")
	}
	if err := h.store.RecordTorrent(ctx, store.TorrentRecord{InfoHash: strings.Repeat("b", 40), Name: "Show - 02", AnimeID: 1,
		EpKey: "2", FileIndex: 0, FilePath: "2.mkv", TotalSize: 100}); err != nil {
		t.Fatal(err)
	}
	if !h.server.holdWhileWatching(ctx, session) {
		t.Error("an episode still arriving does not hold the queue")
	}
	if err := h.store.SetSetting(ctx, "downloads.while_watching", "continue"); err != nil {
		t.Fatal(err)
	}
	if h.server.holdWhileWatching(ctx, session) {
		t.Error("the queue is held though it should carry on while watching")
	}
	h.store.SetSetting(ctx, "downloads.while_watching", "pause")
	h.store.SetCacheBytes(ctx, strings.Repeat("b", 40), 0, 100, true)
	if h.server.holdWhileWatching(ctx, session) {
		t.Error("a finished download holds the queue")
	}
	if !h.server.watchedArrived(ctx, "1-2") {
		t.Error("with no player open, the watched episode should count as arrived")
	}
}

func TestTheNextEpisodeIsReadiedOncePerHour(t *testing.T) {
	h, source := streamHarness(t)
	if code, out := h.call(t, "POST", "/api/stream/open?id=1&episode=1&source="+source, ""); code != http.StatusOK {
		t.Fatalf("open: %d %v", code, out)
	}
	s := h.server
	ready := func(position float64) time.Time {
		s.maybeReadyNext(t.Context(), 1, 1, position, 1400)
		s.readyMu.Lock()
		defer s.readyMu.Unlock()
		return s.readying[sessionID(1, 1)]
	}
	if !ready(1390).IsZero() {
		t.Fatal("readied with no player behind it")
	}
	s.playback = library.NewPlayback(h.store, nil, nil, nil, t.TempDir(), quiet)
	if !ready(600).IsZero() {
		t.Fatal("readied long before the end")
	}
	first := ready(1390)
	if first.IsZero() {
		t.Fatal("not readied near the end")
	}
	if again := ready(1395); !again.Equal(first) {
		t.Fatal("readied twice within the hour")
	}
	s.readyMu.Lock()
	s.readying[sessionID(1, 1)] = time.Now().Add(-time.Hour)
	s.readyMu.Unlock()
	if again := ready(1395); time.Since(again) > time.Minute {
		t.Fatal("not tried again after an hour")
	}

	arriving, ok := s.streams.Episode(sessionID(1, 1))
	if !ok {
		t.Fatal("no session")
	}
	arriving.Source = "http://127.0.0.1:1/torrents/1/stream/0"
	t.Cleanup(func() { arriving.Source = source })
	h.store.RecordTorrent(t.Context(), store.TorrentRecord{InfoHash: strings.Repeat("b", 40), Name: "Show - 01", AnimeID: 1,
		EpKey: "1", FileIndex: 0, FilePath: "1.mkv", TotalSize: 100})
	s.readyMu.Lock()
	clear(s.readying)
	s.readyMu.Unlock()
	if !ready(1395).IsZero() {
		t.Fatal("readied while the open episode is still arriving")
	}
	if s.watchedArrived(t.Context(), sessionID(1, 1)) {
		t.Error("an episode still arriving counts as arrived")
	}
}

type openWindow struct{ events chan player.Event }

func (openWindow) Play(context.Context, player.Options) error { return nil }
func (w openWindow) Events() <-chan player.Event              { return w.events }
func (openWindow) Stop()                                      {}

func TestAPhoneLeavingKeepsTheEpisodeTheWindowPlays(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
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
	hash := strings.Repeat("b", 40)
	if err := h.store.RecordTorrent(ctx, store.TorrentRecord{InfoHash: hash, Name: "Show - 01", AnimeID: 1, EpKey: "1", FilePath: "1.mkv"}); err != nil {
		t.Fatal(err)
	}
	if err := h.store.PinPlaying(ctx, 1, "1", hash, 0); err != nil {
		t.Fatal(err)
	}
	marked := func() bool {
		entries, err := h.store.CacheEntries(ctx)
		if err != nil || len(entries) != 1 {
			t.Fatalf("entries %+v, %v", entries, err)
		}
		return entries[0].Pinned
	}

	window := openWindow{events: make(chan player.Event)}
	h.server.playback = library.NewPlayback(h.store, nil, torrent.NewClient("http://127.0.0.1:1"), window, t.TempDir(), quiet)
	if _, err := h.server.playback.Start(ctx, library.PlayRequest{AnimeID: 1, Episode: 1, External: true}); err != nil {
		t.Fatal(err)
	}
	h.server.leftEpisode(ctx, sessionID(1, 1), 1, 1)
	if !marked() {
		t.Error("a phone that left took the mark off the episode mpv plays")
	}
	close(window.events)
	for end := time.Now().Add(5 * time.Second); h.server.playback.InWindow(1, 1) && time.Now().Before(end); {
		time.Sleep(10 * time.Millisecond)
	}
	h.server.leftEpisode(ctx, sessionID(1, 1), 1, 1)
	if marked() {
		t.Error("the episode stays marked though nobody watches it")
	}
}

func TestASecondViewerKeepsTheFirstOnesAudio(t *testing.T) {
	h, source := streamHarness(t)
	open := func(audio string) (string, float64) {
		t.Helper()
		code, out := h.call(t, "POST", "/api/stream/open?id=1&episode=1&audio="+audio+"&source="+source, "")
		if code != http.StatusOK {
			t.Fatalf("open: %d %v", code, out)
		}
		t.Cleanup(func() { h.server.streams.Close(out["id"].(string)) })
		return out["id"].(string), out["audioTrack"].(float64)
	}
	first, sub := open("sub")
	second, dub := open("dub")
	if second == first || dub == sub {
		t.Fatalf("the second viewer asked for the dub and got track %v of %s", dub, second)
	}
	shared, ok := h.server.streams.Get(first)
	if !ok || float64(shared.AudioTrack()) != sub || shared.Holders() != 1 {
		t.Fatalf("the first viewer's stream: open %v, track %d, %d viewers", ok, shared.AudioTrack(), shared.Holders())
	}
	if third, track := open("sub"); third != first || track != sub {
		t.Errorf("a viewer who wants the same got %s with track %v", third, track)
	}
	for range 2 {
		h.server.streams.Close(first)
	}
	h.server.streams.Close(second)
	if id, dub := open("dub"); id != first || dub == sub {
		t.Fatalf("alone again, dub plays track %v of %s", dub, id)
	}
}

func TestSkipsFoundInSharedSound(t *testing.T) {
	ffmpeg, _ := ffmpegBinaries(t)
	out, err := exec.Command(ffmpeg, "-hide_banner", "-muxers").Output()
	if err != nil || !strings.Contains(string(out), "chromaprint") {
		t.Skip("this ffmpeg has no chromaprint")
	}
	dir := t.TempDir()
	song := "aevalsrc='0.4*sin(2*PI*(220+55*floor(mod(t*2,12)))*t)+0.3*sin(2*PI*(330+40*floor(mod(t,7)))*t)':s=44100:d=90"
	tune := func(d, seed int) string {
		return fmt.Sprintf("aevalsrc='0.4*sin(2*PI*(%d+31*floor(mod(t*%d,11)))*t)':s=44100:d=%d", 180+23*seed, 3+seed%5, d)
	}
	var files []store.LocalFile
	for ep, before := range map[int]int{1: 30, 2: 55} {
		path := filepath.Join(dir, fmt.Sprintf("Show - %02d.mkv", ep))
		if out, err := exec.Command(ffmpeg, "-y", "-hide_banner", "-loglevel", "error",
			"-f", "lavfi", "-i", tune(before, ep), "-f", "lavfi", "-i", song, "-f", "lavfi", "-i", tune(200, ep+5),
			"-f", "lavfi", "-i", "color=black:size=64x64:rate=1", "-filter_complex", "[0][1][2]concat=n=3:v=0:a=1[a]",
			"-map", "3:v", "-map", "[a]", "-shortest", "-c:v", "libx264", "-preset", "ultrafast", "-c:a", "flac", path).CombinedOutput(); err != nil {
			t.Fatalf("%v %s", err, out)
		}
		files = append(files, store.LocalFile{Path: path, Size: 1, AnimeID: 1, Episode: ep, Season: 1, Confidence: 1})
	}
	h := newHarness(t, config.Config{BinDir: filepath.Dir(ffmpeg)}, nil)
	ctx := t.Context()
	episodes := 12
	h.store.ImportList(ctx, []store.Anime{{ID: 1, Romaji: "Show", Synonyms: "[]", Genres: "[]", Episodes: &episodes}}, nil, store.ImportMerge)
	if _, err := h.store.SaveLocalFiles(ctx, 1, files); err != nil {
		t.Fatal(err)
	}
	h.server.findSkips(ctx, 1, 1, []string{"op"})
	for ep, want := range map[int]float64{1: 30, 2: 55} {
		found, err := h.store.OwnSkips(ctx, 1, ep)
		if err != nil || len(found) != 1 || found[0].Source != "found" || found[0].Kind != "op" {
			t.Fatalf("episode %d: %+v, %v", ep, found, err)
		}
		if d := found[0].Start - want; d < -2.5 || d > 2.5 {
			t.Errorf("episode %d opens at %.1f, want about %v", ep, found[0].Start, want)
		}
		if d := found[0].End - (want + 90); d < -0.6 || d > 0.6 {
			t.Errorf("episode %d's opening ends at %.1f, want about %v", ep, found[0].End, want+90)
		}
	}
	marked, err := skipfind.Fingerprint(ctx, ffmpeg, filepath.Join(dir, "Show - 01.mkv"), 30, 90)
	if err != nil {
		t.Fatal(err)
	}
	if err := h.store.SaveSkipPrint(ctx, 1, "op", marked); err != nil {
		t.Fatal(err)
	}
	h.server.findSkips(ctx, 1, 2, []string{"op"})
	found, err := h.store.OwnSkips(ctx, 1, 2)
	if err != nil || len(found) != 1 {
		t.Fatalf("from a marked opening: %+v, %v", found, err)
	}
	if d := found[0].End - 145; d < -1.6 || d > 0.6 {
		t.Errorf("from a marked opening episode 2's ends at %.1f, want about 145 and not later", found[0].End)
	}
	print, ok := h.store.SkipPrint(ctx, 1, "op")
	if !ok || len(print) == 0 {
		t.Fatal("the show's print was not kept")
	}
	if err := h.store.RejectFound(ctx, 1, 2, "op"); err != nil {
		t.Fatal(err)
	}
	h.server.findSkips(ctx, 1, 2, []string{"op"})
	if found, _ := h.store.OwnSkips(ctx, 1, 2); len(found) != 0 {
		t.Errorf("an opening called wrong was found again: %+v", found)
	}
	if found, _ := h.store.OwnSkips(ctx, 1, 1); len(found) != 1 || found[0].Length < 300 {
		t.Errorf("episode 1: %+v, want its opening with the length of its file", found)
	}
}

func TestJimakuFilesAreCheckedAndConverted(t *testing.T) {
	h, source := streamHarness(t)
	ffmpeg, _ := ffmpegBinaries(t)
	h.server.cfg.BinDir = filepath.Dir(ffmpeg)
	if code, out := h.call(t, "POST", "/api/stream/open?id=1&episode=1&source="+source, ""); code != http.StatusOK {
		t.Fatalf("open: %d %v", code, out)
	}
	fetched := 0
	var site *httptest.Server
	site = httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch {
		case strings.HasSuffix(r.URL.Path, "/search"):
			io.WriteString(w, `[{"id":5}]`)
		case strings.HasSuffix(r.URL.Path, "/files"):
			fmt.Fprintf(w, `[{"name":"Show - 01.srt","url":%q,"size":60},{"name":"notes.txt","url":%q,"size":2}]`, site.URL+"/f/1.srt", site.URL+"/f/x.txt")
		case r.URL.Path == "/f/1.srt":
			fetched++
			io.WriteString(w, "1\n00:00:01,000 --> 00:00:03,000\nこんにちは\n")
		default:
			http.NotFound(w, r)
		}
	}))
	defer site.Close()
	h.server.jimaku = jimaku.NewAt(site.URL, site.Client())
	base := "/api/stream/" + sessionID(1, 1) + "/jimaku"
	if code, out := h.call(t, "GET", base, ""); code != http.StatusBadGateway || !strings.Contains(fmt.Sprint(out["error"]), "Jimaku") {
		t.Errorf("with no key: %d %v", code, out)
	}
	h.store.SetSetting(t.Context(), jimakuKey, "key")
	code, out := h.call(t, "GET", base, "")
	files, _ := out["files"].([]any)
	if code != http.StatusOK || len(files) != 1 {
		t.Fatalf("list: %d %v", code, out)
	}
	url := files[0].(map[string]any)["url"].(string)
	for range 2 {
		code, _, body := h.fetch(t, "GET", url)
		if code != http.StatusOK || !strings.Contains(string(body), "[Events]") || !strings.Contains(string(body), "こんにちは") {
			t.Fatalf("file: %d %.200s", code, body)
		}
	}
	if fetched != 1 {
		t.Errorf("fetched %d times, want once", fetched)
	}
	for _, name := range []string{"short", strings.Repeat("z", 16), "..%2f..%2fsecret", "0123456789abcdef"} {
		if code, _, _ := h.fetch(t, "GET", base+"/"+name); code != http.StatusNotFound && code != http.StatusBadRequest {
			t.Errorf("%q answered %d", name, code)
		}
	}
}

func TestHTTPSNameKeepsItsTokenAndTurnsOff(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	ctx := t.Context()
	if code, _ := h.call(t, "POST", "/api/access/https", `{"domain":"myyoru","token":"t"}`); code != http.StatusServiceUnavailable {
		t.Errorf("with no certificates: %d", code)
	}
	notAFolder := filepath.Join(t.TempDir(), "certs")
	if err := os.WriteFile(notAFolder, nil, 0o600); err != nil {
		t.Fatal(err)
	}
	h.server.SetCerts(certs.New(notAFolder, func() string { return "" }, quiet))
	t.Cleanup(h.server.certs.StopDuckDNS)
	if code, _ := h.call(t, "POST", "/api/access/https", `{"domain":"myyoru","token":""}`); code != http.StatusBadRequest {
		t.Errorf("no token anywhere: %d", code)
	}
	if code, _ := h.call(t, "POST", "/api/access/https", `{"domain":"my yoru","token":"t"}`); code != http.StatusBadRequest {
		t.Errorf("a name that can't be one: %d", code)
	}
	h.store.SetSettings(ctx, map[string]string{duckDomainSetting: "old.duckdns.org", duckTokenSetting: "saved-token"})
	if code, out := h.call(t, "POST", "/api/access/https", `{"domain":"NewYoru.duckdns.org","token":" "}`); code != http.StatusOK || out["domain"] != "newyoru.duckdns.org" {
		t.Fatalf("a new name with the saved token: %d %v", code, out)
	}
	token, _ := h.store.Setting(ctx, duckTokenSetting)
	domain, _ := h.store.Setting(ctx, duckDomainSetting)
	if token != "saved-token" || domain != "newyoru.duckdns.org" {
		t.Errorf("saved %q with %q", domain, token)
	}
	if code, out := h.call(t, "POST", "/api/access/https", `{"domain":" "}`); code != http.StatusOK || out["state"] != certs.StateOff {
		t.Fatalf("turned off: %d %v", code, out)
	}
	token, _ = h.store.Setting(ctx, duckTokenSetting)
	domain, _ = h.store.Setting(ctx, duckDomainSetting)
	if token != "" || domain != "" {
		t.Errorf("turned off, yet %q and a token are kept", domain)
	}
}

func TestAnOpenStreamEndsWithTheDevicesAccess(t *testing.T) {
	h := approvalHarness(t, approvalOnce)
	phone := newDevice(t, h)
	phone.get("/?token=s3cret", true)
	id := h.devices(t)[0]["id"].(string)
	h.host(t, "POST", "/api/access/devices/"+id, `{"status":"approved"}`)

	began := make(chan struct{}, 8)
	slow := http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		defer h.server.remote.track(w, r)()
		began <- struct{}{}
		chunk := make([]byte, 64<<10)
		for {
			if _, err := w.Write(chunk); err != nil {
				return
			}
			time.Sleep(5 * time.Millisecond)
		}
	})
	srv := httptest.NewServer(slow)
	defer srv.Close()
	stream := func(path, cookie string) chan error {
		ended := make(chan error, 1)
		ctx, cancel := context.WithTimeout(t.Context(), 20*time.Second)
		t.Cleanup(cancel)
		req, _ := http.NewRequestWithContext(ctx, "GET", srv.URL+path, nil)
		if cookie != "" {
			req.AddCookie(&http.Cookie{Name: deviceCookie, Value: cookie})
		}
		go func() {
			res, err := http.DefaultClient.Do(req)
			if err == nil {
				_, err = io.Copy(io.Discard, res.Body)
				res.Body.Close()
			}
			ended <- err
		}()
		<-began
		return ended
	}
	mine := stream("/api/local/1/stream", phone.cookies[deviceCookie])
	link, other := stream("/x/grant/a.mkv", ""), stream("/api/local/2/stream", "another-device")
	h.host(t, "POST", "/api/access/devices/"+id, `{"status":"denied"}`)
	for name, ended := range map[string]chan error{"its stream": mine, "a player link": link} {
		select {
		case err := <-ended:
			if err == nil {
				t.Errorf("%s ended as if whole", name)
			}
		case <-time.After(10 * time.Second):
			t.Errorf("%s kept going after the device was declined", name)
		}
	}
	select {
	case <-other:
		t.Error("another device's stream was cut too")
	case <-time.After(200 * time.Millisecond):
	}
	h.server.remote.cut(func(*remoteRequest) bool { return true })
	select {
	case <-other:
	case <-time.After(10 * time.Second):
		t.Error("the last stream kept going after everything was cut")
	}
	until(t, "the list to empty", func() bool {
		h.server.remote.mu.Lock()
		defer h.server.remote.mu.Unlock()
		return len(h.server.remote.open) == 0
	})
}

func TestStudioPagesNeverRepeatAShow(t *testing.T) {
	local := func(page int) (string, bool) {
		var nodes []string
		for i := range 25 {
			id := (page-1)*25 + i + 1
			nodes = append(nodes, fmt.Sprintf(`{"id":%d,"title":{"romaji":"Show %d"},"format":"TV","type":"ANIME","popularity":%d}`, id, id, 1000-id))
		}
		return strings.Join(nodes, ","), page < 3
	}
	h, _ := studioHarnessOf(t, local)
	first, _ := browseIDs(t, h, "/api/browse?studio=1&sort=title&perPage=20&page=1")
	seen := map[int]int{}
	for _, id := range first {
		seen[id]++
	}
	until(t, "the whole studio to load", func() bool { return h.server.studioWorks.have(1) })
	for page := 2; page <= 6; page++ {
		ids, _ := browseIDs(t, h, fmt.Sprintf("/api/browse?studio=1&sort=title&perPage=20&page=%d", page))
		for _, id := range ids {
			seen[id]++
		}
	}
	for id, n := range seen {
		if n != 1 {
			t.Errorf("show %d appeared %d times", id, n)
		}
	}
	if len(seen) != 75 {
		t.Errorf("%d shows over all pages, want 75", len(seen))
	}
}
