package server

import (
	"context"
	"crypto/ecdh"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"slices"
	"strings"
	"testing"
	"time"

	"yoru/internal/config"
	"yoru/internal/jobs"
	"yoru/internal/library"
	"yoru/internal/push"
	"yoru/internal/store"
	"yoru/internal/update"
)

var quiet = slog.New(slog.NewTextHandler(io.Discard, nil))

func until(t *testing.T, what string, ok func() bool) {
	t.Helper()
	for deadline := time.Now().Add(5 * time.Second); !ok(); time.Sleep(5 * time.Millisecond) {
		if time.Now().After(deadline) {
			t.Fatal("waited too long for " + what)
		}
	}
}

func TestQueueingEpisodesByNumber(t *testing.T) {
	h, _ := downloadsHarness(t)
	for body, why := range map[string]string{
		`{"episodes":[5]}`:                    "no show",
		`{"animeId":1,"episodes":[]}`:         "no episodes",
		`{"animeId":1,"episodes":[0,-3]}`:     "no real episode",
		`{"animeId":1,"episodes":"everything`: "not JSON",
	} {
		if code, out := h.call(t, "POST", "/api/download/episodes", body); code != http.StatusBadRequest && code != http.StatusServiceUnavailable {
			t.Errorf("%s: %d %v", why, code, out)
		}
	}
	if code, _ := h.call(t, "POST", "/api/download/episodes", `{"animeId":1,"episodes":[6]}`); code != http.StatusServiceUnavailable {
		t.Errorf("with no engine: %d", code)
	}
	h.server.prefetch = library.NewPrefetcher(h.store, nil, nil, quiet)
	if code, out := h.call(t, "POST", "/api/download/episodes", `{"animeId":1,"episodes":[0,-3]}`); code != http.StatusBadRequest {
		t.Errorf("no real episode: %d %v", code, out)
	}
	if code, out := h.call(t, "POST", "/api/download/episodes", `{"animeId":1,"season":1,"episodes":[6,0,6,5,-1,2]}`); code >= 300 {
		t.Fatalf("%d %v", code, out)
	}
	keys, _ := queuedKeys(t, h)
	slices.Sort(keys)
	if !slices.Equal(keys, []string{"2", "3", "4", "5", "6"}) {
		t.Errorf("queue %v, want 5 and 6 added once each", keys)
	}
}

func TestPausingOneEpisodeOfAPack(t *testing.T) {
	h, eng := downloadsHarness(t)
	ctx := t.Context()
	for i, ep := range []string{"7", "8", "9"} {
		if err := h.store.RecordTorrent(ctx, store.TorrentRecord{InfoHash: heldHash, EngineID: 1, Name: "Show", AnimeID: 1,
			EpKey: ep, FileIndex: i, FilePath: ep + ".mkv", TotalSize: 100}); err != nil {
			t.Fatal(err)
		}
	}
	h.store.SetCacheBytes(ctx, heldHash, 2, 100, true)
	at := func(file int, verb string) (int, map[string]any) {
		return h.call(t, "POST", fmt.Sprintf("/api/downloads/%s/files/%d/%s", strings.ToUpper(heldHash), file, verb), "")
	}
	if code, _ := h.call(t, "POST", "/api/downloads/"+heldHash+"/files/one/pause", ""); code != http.StatusBadRequest {
		t.Errorf("a file that is no number: %d", code)
	}
	if code, out := at(0, "pause"); code != http.StatusOK || out["paused"] != true {
		t.Fatalf("pause: %d %v", code, out)
	}
	d := h.server.downloader
	if !eng.did("exclude 0") || eng.did("exclude 1") {
		t.Errorf("the engine was asked %v", eng.actions)
	}
	if !d.PausedByHand(library.FileKey(heldHash, 0)) || d.PausedByHand(library.FileKey(heldHash, 1)) {
		t.Error("the pause did not land on the one episode")
	}
	if code, out := at(0, "resume"); code != http.StatusOK || out["paused"] != false {
		t.Fatalf("resume: %d %v", code, out)
	}
	if d.PausedByHand(library.FileKey(heldHash, 0)) || !eng.did("include 0") || !eng.did("start") {
		t.Errorf("after resuming: still paused, or the engine was not started (%v)", eng.actions)
	}

	d.SetUserPaused(heldHash, true)
	if code, out := at(1, "resume"); code != http.StatusOK {
		t.Fatalf("resume one of a paused pack: %d %v", code, out)
	}
	if d.PausedByHand(heldHash) || !d.PausedByHand(library.FileKey(heldHash, 0)) ||
		d.PausedByHand(library.FileKey(heldHash, 1)) || d.PausedByHand(library.FileKey(heldHash, 2)) {
		t.Error("want the pause moved to the other unfinished episode alone")
	}

	h.server.cache = nil
	if code, _ := at(1, "pause"); code != http.StatusServiceUnavailable {
		t.Errorf("with no engine: %d", code)
	}
}

func TestReleaseHoldRoutes(t *testing.T) {
	h, _ := downloadsHarness(t)
	ctx := t.Context()
	for _, target := range []string{"/api/releases/check", "/api/releases/preview"} {
		if code, _ := h.call(t, "POST", target, ""); code != http.StatusServiceUnavailable {
			t.Errorf("%s with no watcher: %d", target, code)
		}
	}
	finder := library.NewFinder(h.store, h.indexer, quiet)
	h.server.watcher = library.NewWatcher(h.store, finder, h.indexer, quiet)
	for _, target := range []string{"/api/releases/check", "/api/releases/preview"} {
		if code, out := h.call(t, "POST", target, ""); code != http.StatusOK {
			t.Errorf("%s: %d %v", target, code, out)
		}
	}

	if code, out := h.call(t, "GET", "/api/releases/waiting", ""); code != http.StatusOK || len(out["items"].([]any)) != 0 {
		t.Fatalf("no holds: %d %v", code, out)
	}
	since, err := h.store.WaitSince(ctx, 1, 9)
	if err != nil {
		t.Fatal(err)
	}
	h.store.SetAnimePref(ctx, 1, "autodownload.wait_hours", "6")
	_, out := h.call(t, "GET", "/api/releases/waiting", "")
	items := out["items"].([]any)
	if len(items) != 1 {
		t.Fatalf("holds %v", items)
	}
	hold := items[0].(map[string]any)
	if hold["until"] != float64(since.Add(6*time.Hour).Unix()) || !strings.HasPrefix(hold["wants"].(string), "a ") {
		t.Errorf("hold %v, want it to end in six hours and say what for", hold)
	}

	for _, target := range []string{"/api/releases/waiting/0/9", "/api/releases/waiting/1/0", "/api/releases/waiting/x/y"} {
		if code, _ := h.call(t, "POST", target, ""); code != http.StatusBadRequest {
			t.Errorf("%s: %d", target, code)
		}
	}
	if code, out := h.call(t, "POST", "/api/releases/waiting/1/9", ""); code != http.StatusOK || out["queued"] != true {
		t.Fatalf("take it now: %d %v", code, out)
	}
	if keys, _ := queuedKeys(t, h); !slices.Contains(keys, "9") {
		t.Errorf("queue %v, want episode 9", keys)
	}
	if waits, _ := h.store.Waits(ctx, 0); len(waits) != 0 {
		t.Errorf("the hold outlived taking it: %+v", waits)
	}

	if code, _ := h.call(t, "POST", "/api/anime/0/want", `{"episode":3}`); code == http.StatusOK {
		t.Error("wanting an episode of no show went through")
	}
}

func TestJobRoutes(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	if code, _ := h.call(t, "POST", "/api/jobs/cache-sweep", ""); code != http.StatusServiceUnavailable {
		t.Errorf("with no scheduler: %d", code)
	}
	began, release := make(chan struct{}, 2), make(chan struct{})
	s := jobs.New(quiet)
	s.Add(jobs.Job{Name: "slow", Every: time.Hour, Run: func(context.Context) error {
		began <- struct{}{}
		<-release
		return nil
	}})
	ctx, cancel := context.WithCancel(t.Context())
	s.Start(ctx)
	t.Cleanup(func() { close(release); cancel() })
	h.server.jobs = s
	if code, out := h.call(t, "POST", "/api/jobs/nothing", ""); code != http.StatusBadRequest || out["error"] == "" {
		t.Errorf("an unknown job: %d %v", code, out)
	}
	if code, out := h.call(t, "POST", "/api/jobs/slow", ""); code != http.StatusAccepted || out["started"] != "slow" {
		t.Fatalf("start: %d %v", code, out)
	}
	<-began
	if code, _ := h.call(t, "POST", "/api/jobs/slow", ""); code != http.StatusConflict {
		t.Errorf("started again while running: %d", code)
	}
}

func TestCatalogueRoutes(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	h.store.ImportList(t.Context(), []store.Anime{{ID: 1, Romaji: "Show", Synonyms: "[]", Genres: "[]"}}, nil, store.ImportMerge)
	for target, want := range map[string]int{
		"GET /api/corpus":            http.StatusOK,
		"GET /api/franchise":         http.StatusBadRequest,
		"GET /api/franchise?id=1":    http.StatusOK,
		"POST /api/fillers/refresh":  http.StatusServiceUnavailable,
		"POST /api/seadex/refresh":   http.StatusServiceUnavailable,
		"GET /api/access/me":         http.StatusOK,
		"GET /api/access/qr.svg?url": http.StatusPreconditionFailed,
	} {
		method, path, _ := strings.Cut(target, " ")
		code, out := h.call(t, method, path, "")
		if code != want && !strings.Contains(path, "qr.svg") {
			t.Errorf("%s: %d %v, want %d", target, code, out, want)
		}
	}
	h.server.refreshing.Store(true)
	if code, _ := h.call(t, "POST", "/api/corpus/refresh", ""); code != http.StatusConflict {
		t.Errorf("a refresh while one runs: %d", code)
	}
	h.server.refreshing.Store(false)
	if _, out := h.call(t, "GET", "/api/access/me", ""); out["status"] != store.DeviceApproved {
		t.Errorf("the host's own status: %v", out)
	}
	code, header, body := h.fetch(t, "GET", "/api/access/qr.svg?url=https%3A%2F%2Fpc.example%3A4321%2F%3Ftoken%3Dx")
	if code != http.StatusOK || header.Get("Content-Type") != "image/svg+xml" || header.Get("Cache-Control") != "no-store" ||
		!strings.Contains(string(body), "<svg") {
		t.Errorf("QR code: %d %v %.60s", code, header, body)
	}
}

func TestAWaitingDeviceCanAskWhereItStands(t *testing.T) {
	h := approvalHarness(t, approvalOnce)
	phone := newDevice(t, h)
	phone.get("/?token=s3cret", true)
	ask := func() map[string]any {
		res := phone.get("/api/access/me", false)
		defer res.Body.Close()
		var out map[string]any
		json.NewDecoder(res.Body).Decode(&out)
		return out
	}
	if got := ask(); got["status"] != store.DevicePending || got["name"] == "" {
		t.Fatalf("while waiting: %v", got)
	}
	id := h.devices(t)[0]["id"].(string)
	h.host(t, "POST", "/api/access/devices/"+id, `{"status":"approved"}`)
	if got := ask(); got["status"] != store.DeviceApproved {
		t.Fatalf("once accepted: %v", got)
	}
}

func TestUpdateRoutes(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	for _, target := range []string{"/api/update/check", "/api/update/restart"} {
		if code, _ := h.call(t, "POST", target, ""); code != http.StatusServiceUnavailable {
			t.Errorf("%s with no updater: %d", target, code)
		}
	}
	if code, out := h.call(t, "GET", "/api/update/since", ""); code != http.StatusOK || out["current"] != update.Version {
		t.Errorf("since: %d %v", code, out)
	}
	var asked int
	site := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		asked++
		http.Error(w, "down", http.StatusServiceUnavailable)
	}))
	defer site.Close()
	t.Setenv("YORU_UPDATE_API", site.URL)
	dir := t.TempDir()
	h.server.updater = update.New(h.store, dir+"/yoru.exe", dir, quiet)
	code, out := h.call(t, "POST", "/api/update/check", "")
	if code != http.StatusOK || out["checkError"] == "" || out["auto"] != true || asked == 0 {
		t.Errorf("check with the site down: %d %v, asked %d times", code, out, asked)
	}
	before := asked
	phone := httptest.NewRequest("POST", "/api/update/check", nil)
	phone.RemoteAddr = "192.168.1.50:5555"
	rec := httptest.NewRecorder()
	h.server.updateCheck(rec, phone)
	if rec.Code != http.StatusOK || asked != before {
		t.Errorf("a phone's check: %d, and the site was asked %d more times", rec.Code, asked-before)
	}
	if code, out := h.call(t, "POST", "/api/update/restart", ""); code != http.StatusConflict {
		t.Errorf("restart with nothing downloaded: %d %v", code, out)
	}
}

func TestTestAlertGoesToTheDeviceThatAsked(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	if code, _ := h.call(t, "POST", "/api/push/test", `{"endpoint":"https://x.example"}`); code != http.StatusServiceUnavailable {
		t.Errorf("with no sender: %d", code)
	}
	status, got := http.StatusCreated, 0
	site := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		got++
		w.WriteHeader(status)
	}))
	defer site.Close()
	keys, _ := push.NewKeys()
	h.server.push = push.NewSender(keys, h.store, quiet)
	device, _ := ecdh.P256().GenerateKey(nil)
	enc := base64.RawURLEncoding
	for _, path := range []string{"/mine", "/other"} {
		h.store.SavePushSubscription(t.Context(), store.PushSubscription{Endpoint: site.URL + path,
			P256dh: enc.EncodeToString(device.PublicKey().Bytes()), Auth: enc.EncodeToString(make([]byte, 16)), Origin: "https://pc.example"})
	}
	mine := fmt.Sprintf(`{"endpoint":%q}`, site.URL+"/mine")
	if code, out := h.call(t, "POST", "/api/push/test", mine); code != http.StatusOK || out["sent"] != true || got != 1 {
		t.Errorf("sent: %d %v, %d deliveries", code, out, got)
	}
	if code, _ := h.call(t, "POST", "/api/push/test", `{"endpoint":"https://nobody.example"}`); code != http.StatusNotFound {
		t.Errorf("a device that never subscribed: %d", code)
	}
	if code, _ := h.call(t, "POST", "/api/push/test", `{`); code != http.StatusBadRequest {
		t.Errorf("not JSON: %d", code)
	}
	status = http.StatusGone
	if code, _ := h.call(t, "POST", "/api/push/test", mine); code != http.StatusBadGateway {
		t.Errorf("a dead subscription: %d", code)
	}
	if subs, _ := h.store.PushSubscriptions(t.Context()); len(subs) != 1 || !strings.HasSuffix(subs[0].Endpoint, "/other") {
		t.Errorf("subscriptions left %+v, want the dead one forgotten", subs)
	}
}

func TestProgressSavedAwayAllowsForThePhonesClock(t *testing.T) {
	h := watchHarness(t)
	report := `{"animeId":1,"episode":2,"position":600,"duration":1400,"played":100}`
	if code, _ := h.call(t, "POST", "/api/progress", report); code != http.StatusOK {
		t.Fatal(code)
	}
	behind := time.Now().Add(-time.Hour).UnixMilli()
	item := fmt.Sprintf(`{"animeId":1,"episode":2,"position":900,"duration":1400,"played":300,"at":%d}`, behind)
	h.call(t, "POST", "/api/saved/progress", `{"items":[`+item+`]}`)
	if at, _ := h.store.ResumeAt(t.Context(), 1, "2"); at != 600 {
		t.Fatalf("resumes at %v: an hour-old report replaced a newer one", at)
	}
	if code, out := h.call(t, "POST", "/api/saved/progress", fmt.Sprintf(`{"now":%d,"items":[%s]}`, behind, item)); code != http.StatusOK || out["saved"] != float64(1) {
		t.Fatalf("%d %v", code, out)
	}
	if at, _ := h.store.ResumeAt(t.Context(), 1, "2"); at != 900 {
		t.Fatalf("resumes at %v, want 900: the phone's clock is an hour behind, the report is new", at)
	}
}

func TestAutoUpdateHoldsBack(t *testing.T) {
	was, retry := autoUpdateEvery, autoUpdateRetry
	autoUpdateEvery, autoUpdateRetry = time.Millisecond, time.Hour
	t.Cleanup(func() { autoUpdateEvery, autoUpdateRetry = was, retry })
	version := update.Version
	update.Version = "2026.1.1"
	t.Cleanup(func() { update.Version = version })

	run := func(t *testing.T, auto string, failed bool) (downloads int, st update.Status) {
		h := newHarness(t, config.Config{}, nil)
		h.store.SetSetting(t.Context(), "update.auto", auto)
		tries := make(chan string, 100)
		var site *httptest.Server
		site = httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			switch {
			case strings.HasSuffix(r.URL.Path, "/releases/latest"):
				var assets []string
				for _, name := range []string{update.AssetName("2027.1.1"), "SHA256SUMS.txt", "SHA256SUMS.txt.sig"} {
					assets = append(assets, fmt.Sprintf(`{"name":%q,"browser_download_url":%q}`, name, site.URL+"/dl/"+name))
				}
				fmt.Fprintf(w, `{"tag_name":"v2027.1.1","assets":[%s]}`, strings.Join(assets, ","))
			case strings.HasSuffix(r.URL.Path, "/releases"):
				io.WriteString(w, "[]")
			case strings.HasPrefix(r.URL.Path, "/dl/"):
				tries <- r.URL.Path
				http.Error(w, "no", http.StatusNotFound)
			default:
				http.NotFound(w, r)
			}
		}))
		t.Cleanup(site.Close)
		t.Setenv("YORU_UPDATE_API", site.URL)
		dir := t.TempDir()
		u := update.New(h.store, dir+"/yoru.exe", dir+"/staging", quiet)
		h.server.updater = u
		if st, err := u.Check(t.Context()); err != nil || !st.Available {
			t.Fatalf("check: %+v, %v", st, err)
		}
		if failed {
			v := update.Version
			update.Version = "2027.1.1"
			update.RememberFailed(dir + "/yoru.exe")
			update.Version = v
		}
		ctx, cancel := context.WithCancel(t.Context())
		done := make(chan struct{})
		go func() { h.server.AutoUpdate(ctx); close(done) }()
		time.Sleep(300 * time.Millisecond)
		cancel()
		<-done
		until(t, "the download to end", func() bool { s := u.Status().Stage; return s == update.StageIdle || s == update.StageFailed })
		return len(tries), u.Status()
	}

	if n, _ := run(t, "false", false); n != 0 {
		t.Errorf("turned off, yet downloaded %d times", n)
	}
	if n, _ := run(t, "true", true); n != 0 {
		t.Errorf("a version that did not start was downloaded %d times", n)
	}
	n, st := run(t, "true", false)
	if n == 0 || st.Stage != update.StageFailed {
		t.Fatalf("turned on: %d downloads, %+v", n, st)
	}
	if n > 3 {
		t.Errorf("the same version was tried %d times within the hour", n)
	}
}
