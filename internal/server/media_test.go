package server

import (
	"errors"
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"yoru/internal/config"
	"yoru/internal/library"
	"yoru/internal/sound"
	"yoru/internal/store"
	"yoru/internal/torrent"
	"yoru/internal/transcode"
)

func TestDrawnSubtitlesKeepTheChosenSound(t *testing.T) {
	h, source := streamHarnessWith(t, boxASS)
	code, opened := h.call(t, "POST", "/api/stream/open?id=1&episode=1&source="+source, "")
	if code != http.StatusOK {
		t.Fatalf("open answered %d: %v", code, opened)
	}
	session, ok := h.server.streams.Get(sessionID(1, 1))
	if !ok {
		t.Fatal("no session")
	}
	other := 1 - session.AudioTrack()
	wanted := sound.Options{Voice: "high", Night: true}
	session.SetAudioTrack(other)
	session.SetSound(wanted)

	index := opened["subtitles"].([]any)[0].(map[string]any)["index"]
	code, link := h.call(t, "POST", fmt.Sprintf("/api/stream/%s/cast?burn=%v&delay=0", opened["id"], index), "")
	if code != http.StatusOK || link["burned"] != true {
		t.Fatalf("cast link: %d %v", code, link)
	}
	id := fmt.Sprintf("%s-burn%v-0-sound%d", opened["id"], index, other)
	t.Cleanup(func() { h.server.streams.Close(id) })
	burned, ok := h.server.streams.Get(id)
	if !ok {
		t.Fatal("no session for the TV")
	}
	if got := burned.AudioTrack(); got != other {
		t.Errorf("the TV gets audio track %d, want %d", got, other)
	}
	if got := burned.Sound(); got != session.Sound() || got.Voice != "high" || !got.Night {
		t.Errorf("the TV gets the sound %+v, want %+v", got, wanted)
	}
}

func packHarness(t *testing.T) (*harness, string) {
	t.Helper()
	ffmpeg, ffprobe := ffmpegBinaries(t)
	clip := filepath.Join(t.TempDir(), "clip.mkv")
	if out, err := exec.Command(ffmpeg, "-y", "-hide_banner", "-loglevel", "error",
		"-f", "lavfi", "-i", "testsrc2=size=160x120:rate=24:duration=4", "-f", "lavfi", "-i", "sine=duration=4",
		"-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", "-c:a", "aac", clip).CombinedOutput(); err != nil {
		t.Fatalf("%v: %s", err, out)
	}
	engine := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if strings.Contains(r.URL.Path, "/stream/") {
			http.ServeFile(w, r, clip)
			return
		}
		io.WriteString(w, `{"torrents":[]}`)
	}))
	t.Cleanup(engine.Close)
	log := slog.New(slog.DiscardHandler)
	h := newHarness(t, config.Config{}, nil, func(d *Deps) {
		d.Playback = library.NewPlayback(d.Store, nil, torrent.NewClient(engine.URL), nil, t.TempDir(), log)
	})
	h.server.streams = transcode.NewManager(ffmpeg, ffprobe, t.TempDir(), "libx264", log)
	h.server.downloader = library.NewDownloader(h.store, library.NewPrefetcher(h.store, nil, nil, log), nil, log)
	ctx := t.Context()
	for episode := 1; episode <= 2; episode++ {
		if err := h.store.RecordTorrent(ctx, store.TorrentRecord{InfoHash: "pack", EngineID: 1, Name: "pack", AnimeID: 1,
			EpKey: fmt.Sprint(episode), FileIndex: episode - 1, FilePath: fmt.Sprintf("Show - %02d.mkv", episode), TotalSize: 100}); err != nil {
			t.Fatal(err)
		}
		if err := h.store.SetCacheBytes(ctx, "pack", episode-1, 30, false); err != nil {
			t.Fatal(err)
		}
		if err := h.store.PinCache(ctx, "pack", episode-1, true); err != nil {
			t.Fatal(err)
		}
	}
	return h, engine.URL + "/torrents/1/stream/"
}

func pinnedFiles(t *testing.T, h *harness) map[int]bool {
	t.Helper()
	entries, err := h.store.CacheEntries(t.Context())
	if err != nil {
		t.Fatal(err)
	}
	out := map[int]bool{}
	for _, e := range entries {
		if e.InfoHash == "pack" && e.Pinned {
			out[e.FileIndex] = true
		}
	}
	return out
}

func TestLeavingOneEpisodeOfAPackLetsOnlyThatOneGo(t *testing.T) {
	h, stream := packHarness(t)
	ctx := t.Context()
	for episode := 1; episode <= 2; episode++ {
		id := sessionID(1, episode)
		if _, err := h.server.streams.Open(ctx, id, fmt.Sprint(stream, episode-1)); err != nil {
			t.Fatal(err)
		}
		t.Cleanup(func() { h.server.streams.Close(id) })
	}
	if got := pinnedFiles(t, h); !got[0] || !got[1] {
		t.Fatalf("playing %v, want both episodes", got)
	}
	if code, out := h.call(t, "DELETE", "/api/stream/"+sessionID(1, 1), ""); code != http.StatusOK || out["closed"] != true {
		t.Fatalf("close: %d %v", code, out)
	}
	if got := pinnedFiles(t, h); got[0] || !got[1] {
		t.Errorf("marked as playing after the first viewer left: %v, want only the second episode", got)
	}
}

func TestLeavingAnEpisodeSomeoneElseWatchesKeepsIt(t *testing.T) {
	h, stream := packHarness(t)
	ctx := t.Context()
	other := sessionID(1, 1) + "-tv"
	if _, err := h.server.streams.Open(ctx, other, stream+"0"); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { h.server.streams.Close(other) })
	h.server.leftEpisode(ctx, sessionID(1, 1), 1, 1)
	if got := pinnedFiles(t, h); !got[0] {
		t.Errorf("playing %v; the episode another screen reads was let go", got)
	}
}

func TestTwoReleasesOfAnEpisodeAreBothKeptWhilePlaying(t *testing.T) {
	h, stream := packHarness(t)
	ctx := t.Context()
	if err := h.store.RecordTorrent(ctx, store.TorrentRecord{InfoHash: "other", EngineID: 2, Name: "other", AnimeID: 1,
		EpKey: "1", FileIndex: 0, FilePath: "Other - 01.mkv", TotalSize: 100}); err != nil {
		t.Fatal(err)
	}
	pins := func() (out []string) {
		entries, err := h.store.CacheEntries(ctx)
		if err != nil {
			t.Fatal(err)
		}
		for _, e := range entries {
			if e.Pinned && (e.InfoHash == "other" || e.FileIndex == 0) {
				out = append(out, e.InfoHash)
			}
		}
		slices.Sort(out)
		return out
	}
	second := strings.Replace(stream, "/torrents/1/", "/torrents/2/", 1) + "0"
	open := func(source string) string {
		s, err := h.server.streams.Open(ctx, sessionID(1, 1), source)
		if err != nil {
			t.Fatal(err)
		}
		t.Cleanup(func() { h.server.streams.Close(s.ID) })
		if !h.server.keepOpened(ctx, s, 1, 1) {
			t.Fatal("the episode closed while opening")
		}
		return s.ID
	}
	first := open(stream + "0")
	other := open(second)
	if got := pins(); !slices.Equal(got, []string{"other", "pack"}) {
		t.Fatalf("two people on two releases: %v kept, want both", got)
	}
	h.call(t, "DELETE", "/api/stream/"+other, "")
	if got := pins(); !slices.Contains(got, "pack") {
		t.Fatalf("one of them left and the other's release was let go: %v", got)
	}
	h.call(t, "DELETE", "/api/stream/"+first, "")
	if got := pins(); len(got) != 0 {
		t.Errorf("nobody watches, yet %v are kept", got)
	}
}

func TestAFileThatCannotOpenIsExplainedPlainly(t *testing.T) {
	h, _ := streamHarness(t)
	fake := filepath.Join(t.TempDir(), "Show - 02.mkv")
	os.WriteFile(fake, []byte("#EXTM3U\n#EXTINF:6,\nhttp://127.0.0.1:1/x.mp4\n"+strings.Repeat("#\n", 200)), 0o644)
	if _, err := h.store.SaveLocalFiles(t.Context(), 1, []store.LocalFile{
		{Path: fake, Size: 1, AnimeID: 1, Episode: 2, Season: 1, Confidence: 1},
	}); err != nil {
		t.Fatal(err)
	}
	files, err := h.store.LocalFiles(t.Context(), 1, false, store.Paging{Page: 1, PerPage: 10})
	if err != nil {
		t.Fatal(err)
	}
	id := 0
	for _, f := range files.Items {
		if f.Path == fake {
			id = int(f.ID)
		}
	}
	code, out := h.call(t, "POST", fmt.Sprintf("/api/stream/open?id=1&episode=2&source=/api/local/%d/stream", id), "")
	if code != http.StatusUnprocessableEntity || out["error"] != "This file can't be played. Choose another release." {
		t.Errorf("a fake video: %d %v", code, out)
	}

	raw := "ffprobe http://127.0.0.1:3030/torrents/1/stream/0: exit status 1"
	for _, err := range []error{errors.New(raw), fmt.Errorf("%w: %s", transcode.ErrProbeTimeout, raw),
		fmt.Errorf("%w: %s", transcode.ErrUnreadable, raw)} {
		if status, words := openWords(err); status < 400 || strings.Contains(words, "127.0.0.1") || strings.Contains(words, "ffprobe") || !strings.HasSuffix(words, ".") {
			t.Errorf("%v: %d %q", err, status, words)
		}
	}
}

func TestPlanningKeepsTheAlertYouSet(t *testing.T) {
	h := watchHarness(t)
	ctx := t.Context()
	status := func(to string) {
		t.Helper()
		if code, out := h.call(t, "POST", "/api/status", fmt.Sprintf(`{"animeId":1,"status":%q}`, to)); code != http.StatusOK {
			t.Fatalf("%s: %d %v", to, code, out)
		}
	}
	on := func() bool {
		t.Helper()
		follow, err := h.store.FollowOf(ctx, 1)
		if err != nil {
			t.Fatal(err)
		}
		return follow.On
	}
	if err := h.store.SetFollow(ctx, 1, true); err != nil {
		t.Fatal(err)
	}
	status("PLANNING")
	if !on() {
		t.Error("adding the show to Planning turned its alert off")
	}
	status("PLANNING")
	if !on() {
		t.Error("choosing Planning again turned its alert off")
	}
	status("CURRENT")
	status("PLANNING")
	if on() {
		t.Error("a show moved back to Planning still alerts")
	}
}

func TestTheFinderWaitsForSomethingToCompare(t *testing.T) {
	ffmpeg, _ := ffmpegBinaries(t)
	h := newHarness(t, config.Config{BinDir: filepath.Dir(ffmpeg)}, nil)
	if !h.server.canFind() {
		t.Skip("this ffmpeg has no chromaprint")
	}
	h.server.streams = transcode.NewManager(ffmpeg, "ffprobe", t.TempDir(), "libx264", slog.New(slog.DiscardHandler))
	ctx := t.Context()
	episodes := 12
	h.store.ImportList(ctx, []store.Anime{{ID: 1, Romaji: "Show", Synonyms: "[]", Genres: "[]", Episodes: &episodes}}, nil, store.ImportMerge)
	dir := t.TempDir()
	have := func(numbers ...int) {
		t.Helper()
		var files []store.LocalFile
		for _, episode := range numbers {
			files = append(files, store.LocalFile{Path: filepath.Join(dir, fmt.Sprintf("Show - %02d.mkv", episode)),
				Size: 1, AnimeID: 1, Episode: episode, Season: 1, Confidence: 1})
		}
		if _, err := h.store.SaveLocalFiles(ctx, 1, files); err != nil {
			t.Fatal(err)
		}
	}
	idle := func() {
		t.Helper()
		for end := time.Now().Add(20 * time.Second); ; time.Sleep(10 * time.Millisecond) {
			h.server.findMu.Lock()
			busy := h.server.finding[1]
			h.server.findMu.Unlock()
			if !busy {
				return
			}
			if time.Now().After(end) {
				t.Fatal("the finder never ended")
			}
		}
	}
	t.Cleanup(idle)
	both := []string{"op", "ed"}

	if h.server.findSkipsLater(1, 1, both) {
		t.Error("an episode with nothing to compare is asked about again and again")
	}
	have(5)
	if h.server.findSkipsSoon(1, 5, both) {
		t.Error("the finder ran with nothing to compare")
	}
	if len(h.server.findTried) != 0 {
		t.Error("the try was used up with nothing to compare")
	}
	if !h.server.findSkipsLater(1, 6, both) {
		t.Error("an episode still on its way, beside one that is here, is not asked about again")
	}
	have(5, 6)
	if !h.server.findSkipsSoon(1, 5, both) {
		t.Error("the finder did not run once the next episode was there")
	}
	idle()
	if h.server.findSkipsLater(1, 5, both) {
		t.Error("an episode just looked at is asked about again")
	}

	if err := h.store.SaveSkipPrint(ctx, 1, "op", []uint32{1, 2, 3}); err != nil {
		t.Fatal(err)
	}
	if got := h.server.comparable(ctx, 1, 11, both); len(got) != 1 || got[0] != "op" {
		t.Errorf("with only a kept opening, the finder looks for %v", got)
	}
}
