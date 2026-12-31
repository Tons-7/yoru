package server

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"

	"yoru/internal/config"
	"yoru/internal/library"
	"yoru/internal/store"
	"yoru/internal/torrent"
)

type recordingEngine struct {
	mu      sync.Mutex
	actions []string
	stopped bool
}

func (e *recordingEngine) did(action string) bool {
	e.mu.Lock()
	defer e.mu.Unlock()
	return slices.Contains(e.actions, action)
}

const heldHash = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"

func downloadsHarness(t *testing.T) (*harness, *recordingEngine) {
	t.Helper()
	dir := t.TempDir()
	eng := &recordingEngine{}

	mux := http.NewServeMux()
	mux.HandleFunc("GET /torrents", func(w http.ResponseWriter, r *http.Request) {
		json.NewEncoder(w).Encode(map[string]any{
			"torrents": []map[string]any{{"id": 1, "info_hash": heldHash, "name": "Show - 01.mkv"}},
		})
	})
	mux.HandleFunc("GET /torrents/{id}", func(w http.ResponseWriter, r *http.Request) {
		json.NewEncoder(w).Encode(map[string]any{"info_hash": heldHash, "output_folder": filepath.Join(dir, "show")})
	})
	mux.HandleFunc("GET /torrents/{id}/stats/v1", func(w http.ResponseWriter, r *http.Request) {
		eng.mu.Lock()
		defer eng.mu.Unlock()
		if !eng.stopped {
			http.NotFound(w, r)
			return
		}
		json.NewEncoder(w).Encode(map[string]any{"state": "paused", "total_bytes": 400, "progress_bytes": 40})
	})
	mux.HandleFunc("POST /torrents/{id}/{action}", func(w http.ResponseWriter, r *http.Request) {
		eng.mu.Lock()
		eng.actions = append(eng.actions, r.PathValue("action"))
		eng.mu.Unlock()
		fmt.Fprint(w, "{}")
	})
	mux.HandleFunc("POST /torrents/{id}/files/{file}/{action}", func(w http.ResponseWriter, r *http.Request) {
		eng.mu.Lock()
		eng.actions = append(eng.actions, r.PathValue("action")+" "+r.PathValue("file"))
		eng.mu.Unlock()
		fmt.Fprint(w, "{}")
	})
	srv := httptest.NewServer(mux)
	t.Cleanup(srv.Close)

	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	h := newHarness(t, config.Config{}, nil)
	h.server.cache = library.NewCache(h.store, torrent.NewClient(srv.URL), dir, log)
	h.server.downloader = library.NewDownloader(h.store, library.NewPrefetcher(h.store, nil, nil, log), nil, log)

	ctx := context.Background()
	episodes := 12
	if _, err := h.store.ImportList(ctx,
		[]store.Anime{{ID: 1, Romaji: "Show", Synonyms: "[]", Genres: "[]", Episodes: &episodes}},
		nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	if _, err := h.store.Enqueue(ctx, 1, 1, []int{2, 3, 4}); err != nil {
		t.Fatal(err)
	}
	if err := h.store.TrackTorrent(ctx, heldHash, 1, "Show - 01.mkv"); err != nil {
		t.Fatal(err)
	}
	if err := h.store.SetCacheBytes(ctx, heldHash, store.WholeTorrent, 700<<20, true); err != nil {
		t.Fatal(err)
	}
	return h, eng
}

func (h *harness) call(t *testing.T, method, target, body string) (int, map[string]any) {
	t.Helper()
	req := httptest.NewRequest(method, target, strings.NewReader(body))
	req.RemoteAddr = "127.0.0.1:12345"
	req.Host = "127.0.0.1:4321"
	rec := httptest.NewRecorder()
	h.handler.ServeHTTP(rec, req)

	var out map[string]any
	json.NewDecoder(rec.Body).Decode(&out)
	return rec.Code, out
}

func queuedKeys(t *testing.T, h *harness) (keys []string, paused bool) {
	t.Helper()
	code, body := h.call(t, "GET", "/api/download/queue", "")
	if code != http.StatusOK {
		t.Fatalf("queue answered %d: %v", code, body)
	}
	for _, item := range body["items"].([]any) {
		keys = append(keys, item.(map[string]any)["epKey"].(string))
	}
	return keys, body["paused"].(bool)
}

func TestTurningAutoDeleteOnClearsWhatIsAlreadyWatched(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	h.server.cache = library.NewCache(h.store, nil, t.TempDir(), slog.New(slog.NewTextHandler(io.Discard, nil)))
	ctx := context.Background()
	if _, err := h.store.ImportList(ctx, []store.Anime{{ID: 1, Romaji: "Show", Synonyms: "[]", Genres: "[]"}}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	for ep := 1; ep <= 2; ep++ {
		hash := fmt.Sprintf("ep%d", ep)
		if err := h.store.RecordTorrent(ctx, store.TorrentRecord{
			InfoHash: hash, EngineID: ep, Name: hash, AnimeID: 1, EpKey: fmt.Sprint(ep), FilePath: hash, TotalSize: 1 << 30,
		}); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := h.store.MarkWatched(ctx, 1, 1); err != nil {
		t.Fatal(err)
	}
	held := func() map[string]bool {
		entries, _ := h.store.CacheEntries(ctx)
		out := map[string]bool{}
		for _, e := range entries {
			out[e.InfoHash] = true
		}
		return out
	}

	if code, body := h.call(t, "POST", "/api/prefs", `{"key":"cache.autodelete","value":"now"}`); code != http.StatusOK {
		t.Fatalf("prefs answered %d: %v", code, body)
	}
	for end := time.Now().Add(5 * time.Second); held()["ep1"] && time.Now().Before(end); time.Sleep(20 * time.Millisecond) {
	}
	if got := held(); got["ep1"] || !got["ep2"] {
		t.Fatalf("held = %v; the episode watched before the switch should go, the unwatched one stay", got)
	}
}

func watchedShowHarness(t *testing.T) (*harness, func() map[string]bool) {
	t.Helper()
	h := newHarness(t, config.Config{}, nil)
	h.server.cache = library.NewCache(h.store, nil, t.TempDir(), slog.New(slog.NewTextHandler(io.Discard, nil)))
	ctx := context.Background()
	if _, err := h.store.ImportList(ctx, []store.Anime{{ID: 1, Romaji: "Show", Synonyms: "[]", Genres: "[]"}}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	for ep := 1; ep <= 3; ep++ {
		hash := fmt.Sprintf("ep%d", ep)
		if err := h.store.RecordTorrent(ctx, store.TorrentRecord{
			InfoHash: hash, EngineID: ep, Name: hash, AnimeID: 1, EpKey: fmt.Sprint(ep), FilePath: hash, TotalSize: 1 << 30,
		}); err != nil {
			t.Fatal(err)
		}
	}
	return h, func() map[string]bool {
		entries, _ := h.store.CacheEntries(ctx)
		out := map[string]bool{}
		for _, e := range entries {
			out[e.InfoHash] = true
		}
		return out
	}
}

func TestWatchedPreviewThenKeepThem(t *testing.T) {
	h, held := watchedShowHarness(t)
	ctx := context.Background()
	for _, ep := range []int{1, 2} {
		if _, err := h.store.MarkWatched(ctx, 1, ep); err != nil {
			t.Fatal(err)
		}
	}

	code, body := h.call(t, "GET", "/api/cache/watched?mode=now", "")
	if code != http.StatusOK || body["episodes"] != float64(2) {
		t.Fatalf("preview answered %d: %v, want 2 episodes", code, body)
	}
	if _, body := h.call(t, "GET", "/api/cache/watched?mode=keep2", ""); body["episodes"] != float64(0) {
		t.Fatalf("after two more would take %v, want none yet", body["episodes"])
	}
	if _, body := h.call(t, "GET", "/api/cache/watched?mode=off", ""); body["episodes"] != float64(0) {
		t.Fatalf("off would take %v, want none", body["episodes"])
	}

	if code, body := h.call(t, "POST", "/api/cache/watched/keep", `{"mode":"now"}`); code != http.StatusOK || body["kept"] != float64(2) {
		t.Fatalf("keep answered %d: %v, want 2 kept", code, body)
	}
	if code, body := h.call(t, "POST", "/api/prefs", `{"key":"cache.autodelete","value":"now"}`); code != http.StatusOK {
		t.Fatalf("prefs answered %d: %v", code, body)
	}
	if _, err := h.server.cache.AutoDelete(ctx, 0); err != nil {
		t.Fatal(err)
	}
	if got := held(); !got["ep1"] || !got["ep2"] || !got["ep3"] {
		t.Fatalf("held = %v; kept episodes should all stay", got)
	}
	if _, body := h.call(t, "GET", "/api/cache/watched?mode=now", ""); body["episodes"] != float64(0) {
		t.Fatalf("after keeping, preview still counts %v", body["episodes"])
	}
}

func TestUndoableWatchedWaitsBeforeDeleting(t *testing.T) {
	was := undoGrace
	t.Cleanup(func() { undoGrace = was })
	ctx := context.Background()
	mark := func(grace time.Duration) (*harness, func() map[string]bool) {
		t.Helper()
		undoGrace = grace
		h, held := watchedShowHarness(t)
		if err := h.store.SetSetting(ctx, "cache.autodelete", "now"); err != nil {
			t.Fatal(err)
		}
		if code, body := h.call(t, "POST", "/api/watched", `{"animeId":1,"episode":1,"undoable":true}`); code != http.StatusOK {
			t.Fatalf("watched answered %d: %v", code, body)
		}
		return h, held
	}

	h, held := mark(time.Hour)
	if _, err := h.server.cache.Tidy(ctx); err != nil {
		t.Fatal(err)
	}
	if !held()["ep1"] {
		t.Fatal("the regular tidy deleted an episode whose mark can still be undone")
	}

	_, held = mark(20 * time.Millisecond)
	for end := time.Now().Add(5 * time.Second); held()["ep1"] && time.Now().Before(end); time.Sleep(20 * time.Millisecond) {
	}
	if got := held(); got["ep1"] || !got["ep2"] {
		t.Fatalf("held = %v; once the undo is over the watched one should go", got)
	}
}

func TestQueueListsWhatIsWaitingInOrder(t *testing.T) {
	h, _ := downloadsHarness(t)

	code, body := h.call(t, "GET", "/api/download/queue", "")
	if code != http.StatusOK {
		t.Fatalf("status %d: %v", code, body)
	}
	if keys, _ := queuedKeys(t, h); strings.Join(keys, ",") != "2,3,4" {
		t.Errorf("queue lists %v, want 2,3,4", keys)
	}
	if waiting := body["waiting"].(map[string]any); waiting["1"] != float64(3) {
		t.Errorf("waiting = %v, want three for the show", waiting)
	}
}

func TestPauseAllAndResumeOverTheAPI(t *testing.T) {
	h, _ := downloadsHarness(t)

	if code, body := h.call(t, "POST", "/api/download/queue/pause", ""); code != http.StatusOK || body["paused"] != true {
		t.Fatalf("pause answered %d %v", code, body)
	}
	if _, paused := queuedKeys(t, h); !paused {
		t.Error("the queue does not report itself paused")
	}

	if code, body := h.call(t, "POST", "/api/download/queue/resume", ""); code != http.StatusOK || body["paused"] != false {
		t.Fatalf("resume answered %d %v", code, body)
	}
	if _, paused := queuedKeys(t, h); paused {
		t.Error("the queue still reports itself paused after resume")
	}
}

func TestDownloadNowMovesAnEpisodeFirstAndResumes(t *testing.T) {
	h, _ := downloadsHarness(t)
	h.call(t, "POST", "/api/download/queue/pause", "")

	code, body := h.call(t, "POST", "/api/download/queue/now", `{"animeId":1,"epKey":"4"}`)
	if code != http.StatusOK || body["moved"] != true {
		t.Fatalf("answered %d %v", code, body)
	}
	keys, paused := queuedKeys(t, h)
	if strings.Join(keys, ",") != "4,2,3" {
		t.Errorf("queue is %v, want 4 first", keys)
	}
	if paused {
		t.Error("the queue stayed paused after Download now")
	}

	if _, body := h.call(t, "POST", "/api/download/queue/now", `{"animeId":1,"epKey":"99"}`); body["moved"] != false {
		t.Errorf("an episode not in the queue was reported moved: %v", body)
	}
	if code, _ := h.call(t, "POST", "/api/download/queue/now", `not json`); code != http.StatusBadRequest {
		t.Errorf("a malformed request answered %d, want 400", code)
	}
}

func TestChangeReleaseQueuesTheChoiceAtTheFront(t *testing.T) {
	h, _ := downloadsHarness(t)
	h.server.prefetch = library.NewPrefetcher(h.store, nil, nil, slog.New(slog.NewTextHandler(io.Discard, nil)))
	const hash = "abcdefabcdefabcdefabcdefabcdefabcdefabcd"

	code, body := h.call(t, "POST", "/api/download/release",
		`{"animeId":1,"episode":7,"infoHash":"ABCDEFabcdefabcdefabcdefabcdefabcdefabcd","title":"[Group] Show - 07"}`)
	if code != http.StatusAccepted || body["infoHash"] != hash {
		t.Fatalf("answered %d %v", code, body)
	}
	keys, _ := queuedKeys(t, h)
	if strings.Join(keys, ",") != "7,2,3,4" {
		t.Errorf("queue is %v, want 7 first", keys)
	}
	items, _ := h.store.QueuedDownloads(context.Background())
	if items[0].Episode != 7 || items[0].InfoHash != hash || items[0].Release != "[Group] Show - 07" {
		t.Errorf("queued = %+v, want the release on episode 7", items[0])
	}

	if code, _ := h.call(t, "POST", "/api/download/release", `{"animeId":1,"episode":3,"infoHash":"`+hash+`"}`); code != http.StatusAccepted {
		t.Fatalf("answered %d", code)
	}
	if keys, _ := queuedKeys(t, h); strings.Join(keys, ",") != "3,7,2,4" {
		t.Errorf("queue is %v, want 3 first", keys)
	}

	for _, bad := range []string{`{"animeId":1,"episode":3,"infoHash":"short"}`, `{"animeId":1,"infoHash":"` + hash + `"}`, `nope`} {
		if code, _ := h.call(t, "POST", "/api/download/release", bad); code != http.StatusBadRequest {
			t.Errorf("%s answered %d, want 400", bad, code)
		}
	}
}

func TestPuttingAChosenReleaseBackInLineDoesNotStartIt(t *testing.T) {
	h, _ := downloadsHarness(t)
	h.server.prefetch = library.NewPrefetcher(h.store, nil, nil, slog.New(slog.NewTextHandler(io.Discard, nil)))
	const hash = "abcdefabcdefabcdefabcdefabcdefabcdefabcd"

	if code, body := h.call(t, "POST", "/api/download/release", `{"animeId":1,"episode":7,"infoHash":"`+hash+`","inLine":true}`); code != http.StatusAccepted {
		t.Fatalf("answered %d %v", code, body)
	}
	if keys, _ := queuedKeys(t, h); strings.Join(keys, ",") != "2,3,4,7" {
		t.Errorf("queue is %v, want 7 last", keys)
	}
	items, _ := h.store.QueuedDownloads(context.Background())
	if last := items[len(items)-1]; last.InfoHash != hash || last.State != "pending" {
		t.Errorf("queued = %+v, want the release waiting in line", last)
	}
}

func TestResumingOneEpisodeOfAStoppedPackLeavesTheOthersAsTheyWere(t *testing.T) {
	h, eng := downloadsHarness(t)
	ctx := context.Background()
	for i, ep := range []string{"2", "3", "4", "5"} {
		if err := h.store.RecordTorrent(ctx, store.TorrentRecord{InfoHash: heldHash, EngineID: 1, Name: "[Pack] Show", AnimeID: 1,
			EpKey: ep, FilePath: "Show - 0" + ep + ".mkv", FileIndex: i + 1, TotalSize: 100}); err != nil {
			t.Fatal(err)
		}
	}
	pause := func(file string) {
		t.Helper()
		if code, body := h.call(t, "POST", "/api/downloads/"+heldHash+"/files/"+file+"/pause", ""); code != http.StatusOK {
			t.Fatalf("pause answered %d %v", code, body)
		}
	}
	pause("1")
	pause("2")
	eng.mu.Lock()
	eng.actions, eng.stopped = nil, true
	eng.mu.Unlock()

	if code, body := h.call(t, "POST", "/api/downloads/"+heldHash+"/files/1/resume", ""); code != http.StatusOK || body["inLine"] != float64(1) {
		t.Fatalf("resume answered %d %v", code, body)
	}
	states := map[string]string{}
	rows, err := h.store.QueuedDownloads(ctx)
	if err != nil {
		t.Fatal(err)
	}
	for _, q := range rows {
		states[q.EpKey] = q.State
	}
	if states["2"] != "pending" || states["3"] != "paused" || states["4"] != "pending" {
		t.Errorf("queue is %v, want episode 2 back in line and the others as they were", states)
	}
	if h.server.downloader.PausedByHand(library.FileKey(heldHash, 3)) || h.server.downloader.PausedByHand(library.FileKey(heldHash, 4)) {
		t.Error("an episode nobody paused counts as paused by hand")
	}
	if !h.server.downloader.PausedByHand(library.FileKey(heldHash, 2)) {
		t.Error("the other paused episode was resumed too")
	}
	if !eng.did("exclude 4") || eng.did("exclude 1") || eng.did("start") {
		t.Errorf("the engine was told %v, want the loose episode held back and nothing started ahead of the line", eng.actions)
	}

	if _, err := h.store.Dequeue(ctx, 1, "2"); err != nil {
		t.Fatal(err)
	}
	if code, body := h.call(t, "POST", "/api/downloads/"+heldHash+"/files/1/resume", ""); code != http.StatusOK || body["inLine"] != float64(0) {
		t.Fatalf("resume out of line answered %d %v", code, body)
	}
	if !eng.did("include 1") || !eng.did("start") {
		t.Errorf("the engine was told %v, want the episode started", eng.actions)
	}
}

func TestCancelDropsSeveralEpisodesAndLeavesTheRest(t *testing.T) {
	h, _ := downloadsHarness(t)

	if code, body := h.call(t, "DELETE", "/api/download/all/1?episode=2&episode=4", ""); code != http.StatusOK || body["cancelled"] != float64(2) {
		t.Fatalf("cancelling two answered %d %v", code, body)
	}
	if keys, _ := queuedKeys(t, h); strings.Join(keys, ",") != "3" {
		t.Errorf("queue is %v, want only 3", keys)
	}
}

func TestCancelDropsOneEpisodeOrTheWholeShow(t *testing.T) {
	h, _ := downloadsHarness(t)

	if code, body := h.call(t, "DELETE", "/api/download/all/1?episode=3", ""); code != http.StatusOK || body["cancelled"] != float64(1) {
		t.Fatalf("cancelling one answered %d %v", code, body)
	}
	if keys, _ := queuedKeys(t, h); strings.Join(keys, ",") != "2,4" {
		t.Errorf("queue is %v, want 2,4", keys)
	}

	if _, body := h.call(t, "DELETE", "/api/download/all/1", ""); body["cancelled"] != float64(2) {
		t.Errorf("cancelling the show removed %v, want 2", body["cancelled"])
	}
	if keys, _ := queuedKeys(t, h); len(keys) != 0 {
		t.Errorf("queue still holds %v", keys)
	}
	if code, _ := h.call(t, "DELETE", "/api/download/all/zero", ""); code != http.StatusBadRequest {
		t.Errorf("a missing show id answered %d, want 400", code)
	}
}

func TestPausingOneDownloadReachesTheEngine(t *testing.T) {
	h, eng := downloadsHarness(t)

	if code, body := h.call(t, "POST", "/api/downloads/"+heldHash+"/pause", ""); code != http.StatusOK || body["paused"] != true {
		t.Fatalf("pause answered %d %v", code, body)
	}
	if !eng.did("pause") {
		t.Error("the engine was never told to pause")
	}
	if code, body := h.call(t, "POST", "/api/downloads/"+heldHash+"/resume", ""); code != http.StatusOK || body["paused"] != false {
		t.Fatalf("resume answered %d %v", code, body)
	}
	if !eng.did("start") {
		t.Error("the engine was never told to start again")
	}
	if code, _ := h.call(t, "POST", "/api/downloads/"+strings.Repeat("b", 40)+"/pause", ""); code == http.StatusOK {
		t.Error("pausing a download the engine does not hold was reported as done")
	}
}

func kept(t *testing.T, h *harness) bool {
	t.Helper()
	entries, err := h.store.CacheEntries(context.Background())
	if err != nil || len(entries) != 1 {
		t.Fatalf("cache entries: %v, %v", entries, err)
	}
	return entries[0].Kept
}

func TestKeepAndUnkeepADownload(t *testing.T) {
	h, _ := downloadsHarness(t)

	code, body := h.call(t, "POST", "/api/downloads/"+heldHash+"/keep", "")
	if code != http.StatusOK || body["kept"] != true || body["infoHash"] != heldHash {
		t.Fatalf("keep answered %d %v", code, body)
	}
	if !kept(t, h) {
		t.Error("the download was not marked kept")
	}
	if code, _ := h.call(t, "POST", "/api/downloads/"+heldHash+"/unkeep", ""); code != http.StatusOK || kept(t, h) {
		t.Errorf("unkeep answered %d and left it kept=%v", code, kept(t, h))
	}
	if code, _ := h.call(t, "POST", "/api/downloads/"+strings.Repeat("b", 40)+"/keep", ""); code == http.StatusOK {
		t.Error("keeping a download that does not exist was reported as done")
	}
}

func TestResumeTakesADownloadOutOfLoadedAhead(t *testing.T) {
	h, _ := downloadsHarness(t)
	ctx := context.Background()
	loadedAhead := func(t *testing.T) bool {
		t.Helper()
		list, err := h.store.ReadiedTorrents(ctx)
		if err != nil {
			t.Fatal(err)
		}
		return len(list) == 1
	}
	mark := func(t *testing.T) {
		t.Helper()
		if err := h.store.MarkReadied(ctx, heldHash, time.Now().Unix()); err != nil {
			t.Fatal(err)
		}
		if !loadedAhead(t) {
			t.Fatal("the download was not marked as loaded ahead")
		}
	}

	mark(t)
	if code, body := h.call(t, "POST", "/api/downloads/"+heldHash+"/resume", ""); code != http.StatusOK {
		t.Fatalf("resume answered %d %v", code, body)
	}
	if loadedAhead(t) {
		t.Error("Resume left the download set to go within the hour")
	}

	mark(t)
	if code, body := h.call(t, "POST", "/api/downloads/"+heldHash+"/files/0/resume", ""); code != http.StatusOK {
		t.Fatalf("resuming its episode answered %d %v", code, body)
	}
	if loadedAhead(t) {
		t.Error("resuming its episode left the download set to go within the hour")
	}
}

func TestRemoveRefusesWhatIsPlayingThenDeletes(t *testing.T) {
	h, eng := downloadsHarness(t)
	ctx := context.Background()

	if err := h.store.PinCache(ctx, heldHash, store.WholeTorrent, true); err != nil {
		t.Fatal(err)
	}
	if code, body := h.call(t, "DELETE", "/api/downloads/"+heldHash, ""); code != http.StatusConflict ||
		body["error"] != "That episode is playing right now." || eng.did("delete") {
		t.Fatalf("removing a playing episode answered %d %v", code, body)
	}
	unknown := strings.Repeat("e", 40)
	for _, path := range []string{unknown, unknown + "/files/0"} {
		if code, body := h.call(t, "DELETE", "/api/downloads/"+path, ""); code != http.StatusNotFound || body["error"] != "That download is already gone." {
			t.Errorf("removing %s answered %d %v", path, code, body)
		}
	}

	if err := h.store.PinCache(ctx, heldHash, store.WholeTorrent, false); err != nil {
		t.Fatal(err)
	}
	code, body := h.call(t, "DELETE", "/api/downloads/"+heldHash, "")
	if code != http.StatusOK || body["freedBytes"] != float64(700<<20) {
		t.Fatalf("remove answered %d %v", code, body)
	}
	if !eng.did("delete") {
		t.Error("the engine was never told to delete the data")
	}
	if entries, _ := h.store.CacheEntries(ctx); len(entries) != 0 {
		t.Errorf("the record of the download is still there: %v", entries)
	}
}

func TestClearSparesKeptDownloads(t *testing.T) {
	h, _ := downloadsHarness(t)
	h.call(t, "POST", "/api/downloads/"+heldHash+"/keep", "")

	if _, body := h.call(t, "POST", "/api/downloads/clear", ""); body["removed"] != float64(0) {
		t.Fatalf("clear removed a kept download: %v", body)
	}
	h.call(t, "POST", "/api/downloads/"+heldHash+"/unkeep", "")
	if _, body := h.call(t, "POST", "/api/downloads/clear", ""); body["removed"] != float64(1) {
		t.Errorf("clear removed %v, want the one download", body["removed"])
	}
}

func TestDownloadActionsWithoutAnEngine(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)

	if code, body := h.call(t, "GET", "/api/downloads", ""); code != http.StatusOK || len(body["items"].([]any)) != 0 {
		t.Errorf("the list answered %d %v, want an empty list", code, body)
	}
	for _, target := range []string{"POST /api/downloads/x/pause", "POST /api/downloads/x/keep", "DELETE /api/downloads/x", "POST /api/downloads/clear"} {
		method, path, _ := strings.Cut(target, " ")
		if code, _ := h.call(t, method, path, ""); code != http.StatusServiceUnavailable {
			t.Errorf("%s answered %d, want 503", target, code)
		}
	}
}

func TestQueueSaysItWaitsForTheEpisodeOnScreen(t *testing.T) {
	h, _ := downloadsHarness(t)
	if _, body := h.call(t, "GET", "/api/download/queue", ""); body["watching"] != false {
		t.Fatalf("watching with nothing on screen: %v", body["watching"])
	}
	h.server.downloader.Hold("1-1")
	if _, body := h.call(t, "GET", "/api/download/queue", ""); body["watching"] != true {
		t.Fatalf("an episode plays, yet the queue doesn't say it waits for it: %v", body["watching"])
	}
	if code, body := h.call(t, "POST", "/api/download/queue/proceed", ""); code != 200 || body["watching"] != false {
		t.Fatalf("Download anyway: HTTP %d %v", code, body)
	}
	if h.server.downloader.Held() {
		t.Error("the queue still stands down after Download anyway")
	}
}

func TestTurningOffThePauseWhileWatchingFreesTheQueue(t *testing.T) {
	h, _ := downloadsHarness(t)
	h.server.downloader.Hold("1-1")
	set := func(value string) {
		t.Helper()
		if code, body := h.call(t, "POST", "/api/prefs", `{"key":"downloads.while_watching","value":"`+value+`"}`); code != http.StatusOK {
			t.Fatalf("set %s: HTTP %d %v", value, code, body)
		}
	}
	set("pause")
	if !h.server.downloader.Held() {
		t.Fatal("the queue runs though it should pause while watching")
	}
	set("continue")
	if h.server.downloader.Held() {
		t.Error("the queue still waits after the setting was changed to keep downloading")
	}
}

func TestDownloadsWaitForWiFiUnlessMobileDataIsAllowed(t *testing.T) {
	h, _ := downloadsHarness(t)
	ask := func(method, path, body string) map[string]any {
		t.Helper()
		code, got := h.call(t, method, path, body)
		if code != http.StatusOK {
			t.Fatalf("%s %s: HTTP %d %v", method, path, code, got)
		}
		return got
	}
	if ask("POST", "/api/network/mobile", `{"mobile":true}`)["mobile"] != true {
		t.Fatal("downloads don't wait on mobile data")
	}
	if queue := ask("GET", "/api/download/queue", ""); queue["mobile"] != true || queue["paused"] != false {
		t.Fatalf("the queue doesn't say what it waits for: %v", queue)
	}
	ask("POST", "/api/prefs", `{"key":"downloads.on_mobile_data","value":"continue"}`)
	if h.server.downloader.Held() {
		t.Error("the queue still waits after mobile data was allowed")
	}
	ask("POST", "/api/prefs", `{"key":"downloads.on_mobile_data","value":"wait"}`)
	if !h.server.downloader.Held() {
		t.Error("the queue goes on after mobile data was taken back")
	}
	if ask("POST", "/api/network/mobile", `{"mobile":false}`)["mobile"] != false || h.server.downloader.Held() {
		t.Error("the queue still waits on Wi-Fi")
	}
}

func TestArrangeQueueMovesAndPauses(t *testing.T) {
	h, _ := downloadsHarness(t)
	arrange := func(body string) int {
		t.Helper()
		code, _ := h.call(t, "POST", "/api/download/queue/arrange", body)
		return code
	}
	order := func() string {
		t.Helper()
		keys, _ := queuedKeys(t, h)
		return strings.Join(keys, ",")
	}
	if arrange(`{"animeId":1,"epKey":"4","action":"before","target":{"animeId":1,"epKey":"2"}}`) != 200 || order() != "4,2,3" {
		t.Fatalf("before: %s, want 4,2,3", order())
	}
	if arrange(`{"animeId":1,"epKey":"4","action":"after","target":{"animeId":1,"epKey":"3"}}`) != 200 || order() != "2,3,4" {
		t.Fatalf("after: %s, want 2,3,4", order())
	}
	if arrange(`{"animeId":1,"epKey":"3","action":"top"}`) != 200 || order() != "3,2,4" {
		t.Fatalf("top: %s, want 3,2,4", order())
	}
	if arrange(`{"animeId":1,"epKey":"3","action":"bottom"}`) != 200 || order() != "2,4,3" {
		t.Fatalf("bottom: %s, want 2,4,3", order())
	}
	if arrange(`{"animeId":1,"epKey":"3","action":"pause"}`) != 200 {
		t.Fatal("pause refused")
	}
	_, body := h.call(t, "GET", "/api/download/queue", "")
	for _, item := range body["items"].([]any) {
		if q := item.(map[string]any); q["epKey"] == "3" && q["state"] != "paused" {
			t.Errorf("episode 3 is %v after pause", q["state"])
		}
	}
	if arrange(`{"animeId":1,"epKey":"3","action":"before"}`) != http.StatusBadRequest {
		t.Error("before without a target was accepted")
	}
	if arrange(`{"animeId":1,"epKey":"3","action":"sideways"}`) != http.StatusBadRequest {
		t.Error("an unknown action was accepted")
	}
	if arrange(`{"action":"top"}`) != http.StatusBadRequest {
		t.Error("no episode was accepted")
	}
}

func TestClearFinishedSparesUnfinished(t *testing.T) {
	h, _ := downloadsHarness(t)
	ctx := context.Background()
	if err := h.store.TrackTorrent(ctx, "half", 2, "Show - 02.mkv"); err != nil {
		t.Fatal(err)
	}
	if err := h.store.SetCacheBytes(ctx, "half", store.WholeTorrent, 100<<20, false); err != nil {
		t.Fatal(err)
	}
	if _, body := h.call(t, "POST", "/api/downloads/clear?scope=completed", ""); body["removed"] != float64(1) {
		t.Fatalf("clear finished removed %v, want the one finished download", body["removed"])
	}
	entries, _ := h.store.CacheEntries(ctx)
	if len(entries) != 1 || entries[0].InfoHash != "half" {
		t.Fatalf("left %+v, want the unfinished download", entries)
	}
	h.call(t, "POST", "/api/downloads/clear?scope=all", "")
	if entries, _ := h.store.CacheEntries(ctx); len(entries) != 0 {
		t.Fatalf("clear all left %+v", entries)
	}
}
