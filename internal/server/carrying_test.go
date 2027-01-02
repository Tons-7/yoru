package server

import (
	"bytes"
	"encoding/base64"
	"encoding/json"
	"io"
	"log/slog"
	"maps"
	"net/http"
	"net/http/httptest"
	"slices"
	"strconv"
	"strings"
	"sync"
	"testing"
	"time"

	"yoru/internal/config"
	"yoru/internal/indexer"
	"yoru/internal/library"
	"yoru/internal/store"
)

func init() { carryLook = 10 * time.Millisecond }

type lockedLog struct {
	mu  sync.Mutex
	buf bytes.Buffer
}

func (l *lockedLog) Write(p []byte) (int, error) {
	l.mu.Lock()
	defer l.mu.Unlock()
	return l.buf.Write(p)
}

func (l *lockedLog) String() string {
	l.mu.Lock()
	defer l.mu.Unlock()
	return l.buf.String()
}

type carryLab struct {
	t         *testing.T
	pc, phone *harness
	link      string
	logs      *lockedLog
	wire      *lockedLog
	onTheWay  func(path string, body []byte) []byte
	onTheBack func(path string, body []byte) []byte
}

func anilistFor(t *testing.T, token string, id int) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		body, _ := io.ReadAll(r.Body)
		switch {
		case strings.Contains(string(body), "mutation"):
			t.Errorf("the copy wrote to AniList: %s", body)
			io.WriteString(w, `{"data":{}}`)
		case r.Header.Get("Authorization") != "Bearer "+token:
			w.WriteHeader(http.StatusUnauthorized)
			io.WriteString(w, `{"errors":[{"message":"Invalid token","status":401}]}`)
		case strings.Contains(string(body), "MediaListCollection"):
			io.WriteString(w, `{"data":{"MediaListCollection":{"hasNextChunk":false,"lists":[]}}}`)
		default:
			io.WriteString(w, `{"data":{"Viewer":{"id":`+strconv.Itoa(id)+`,"name":"tony","mediaListOptions":{"scoreFormat":"POINT_10"}}}}`)
		}
	}
}

func newCarryLab(t *testing.T) *carryLab {
	t.Helper()
	lab := &carryLab{t: t, logs: &lockedLog{}, wire: &lockedLog{}}
	logging := func(d *Deps) {
		d.Log = slog.New(slog.NewTextHandler(lab.logs, &slog.HandlerOptions{Level: slog.LevelDebug}))
	}
	lab.pc = newHarness(t, config.Config{}, anilistFor(t, jwt, 7), logging)
	lab.phone = newHarness(t, config.Config{}, anilistFor(t, jwt, 7), logging)
	lab.pc.server.token = "s3cret"

	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		body, _ := io.ReadAll(r.Body)
		lab.wire.Write(body)
		if lab.onTheWay != nil {
			body = lab.onTheWay(r.URL.Path, body)
		}
		r.Body, r.ContentLength = io.NopCloser(bytes.NewReader(body)), int64(len(body))
		r.RemoteAddr, r.Host = "192.168.1.70:5555", "192.168.1.10:4321"
		r.Header.Del("Accept-Encoding")
		rec := httptest.NewRecorder()
		lab.pc.handler.ServeHTTP(rec, r)
		answer := rec.Body.Bytes()
		lab.wire.Write(answer)
		if lab.onTheBack != nil {
			answer = lab.onTheBack(r.URL.Path, answer)
		}
		w.Header().Set("Content-Type", "application/json")
		w.WriteHeader(rec.Code)
		w.Write(answer)
	}))
	t.Cleanup(srv.Close)
	t.Cleanup(func() {
		lab.phone.server.carry.clear()
		lab.pc.server.carry.clear()
	})
	lab.link = srv.URL
	return lab
}

func (l *carryLab) start(way string) {
	l.t.Helper()
	if code, body := l.phone.call(l.t, "POST", "/api/carry", `{"base":"`+l.link+`","way":"`+way+`"}`); code != http.StatusOK {
		l.t.Fatalf("start: %d %v", code, body)
	}
}

func (l *carryLab) stage(h *harness, want string) map[string]any {
	l.t.Helper()
	deadline := time.Now().Add(10 * time.Second)
	for {
		_, body := h.call(l.t, "GET", "/api/carry", "")
		if body["stage"] == want {
			return body
		}
		if time.Now().After(deadline) {
			l.t.Fatalf("never got to %s: %v", want, body)
		}
		time.Sleep(5 * time.Millisecond)
	}
}

func (l *carryLab) code() string {
	l.t.Helper()
	return l.stage(l.phone, carryWaiting)["code"].(string)
}

func (l *carryLab) enter(code string, sure bool) (int, map[string]any) {
	l.t.Helper()
	return l.pc.call(l.t, "POST", "/api/pair", `{"code":"`+code+`","confirm":`+strconv.FormatBool(sure)+`}`)
}

func (l *carryLab) allow(way string) {
	l.t.Helper()
	l.start(way)
	if status, body := l.enter(l.code(), true); status != http.StatusOK || body["allowed"] != true || body["carry"] != way {
		l.t.Fatalf("allow: %d %v", status, body)
	}
}

func (l *carryLab) apply(h *harness, parts ...string) map[string]any {
	l.t.Helper()
	raw, _ := json.Marshal(map[string]any{"parts": parts})
	status, body := h.call(l.t, "POST", "/api/carry/apply", string(raw))
	if status != http.StatusOK {
		l.t.Fatalf("apply: %d %v", status, body)
	}
	return body["failed"].(map[string]any)
}

func remoteCall(h *harness, path, bearer string, body []byte, headers ...string) (int, map[string]any) {
	req := httptest.NewRequest("POST", path, bytes.NewReader(body))
	req.Host, req.RemoteAddr = "192.168.1.10:4321", "192.168.1.70:5555"
	if bearer != "" {
		req.Header.Set("Authorization", "Bearer "+bearer)
	}
	for i := 0; i+1 < len(headers); i += 2 {
		req.Header.Set(headers[i], headers[i+1])
	}
	rec := httptest.NewRecorder()
	h.handler.ServeHTTP(rec, req)
	var out map[string]any
	json.NewDecoder(rec.Body).Decode(&out)
	return rec.Code, out
}

func askToCarry(t *testing.T, h *harness, way string) (code, secret string) {
	t.Helper()
	_, public, err := carryKeys()
	if err != nil {
		t.Fatal(err)
	}
	status, body := remoteCall(h, "/api/carry/ask", "", []byte(`{"way":"`+way+`"}`))
	if status != http.StatusOK || body["code"] != nil || body["key"] != nil {
		t.Fatalf("ask: %d %v", status, body)
	}
	secret = body["secret"].(string)
	raw, _ := json.Marshal(map[string]any{"key": public})
	status, body = remoteCall(h, "/api/carry/key", secret, raw)
	if status != http.StatusOK {
		t.Fatalf("key: %d %v", status, body)
	}
	theirs, err := base64.StdEncoding.DecodeString(body["key"].(string))
	if err != nil {
		t.Fatal(err)
	}
	return carryCode(way, public, theirs), secret
}

func set(t *testing.T, h *harness, values map[string]string) {
	t.Helper()
	if err := h.store.SetSettings(t.Context(), values); err != nil {
		t.Fatal(err)
	}
}

func hold(t *testing.T, h *harness, entries ...store.ExportEntry) {
	t.Helper()
	if _, err := h.store.ImportEntries(t.Context(), entries); err != nil {
		t.Fatal(err)
	}
}

func setting(t *testing.T, h *harness, key string) string {
	t.Helper()
	value, err := h.store.Setting(t.Context(), key)
	if err != nil {
		t.Fatal(err)
	}
	return value
}

func sitesOf(t *testing.T, h *harness) []string {
	t.Helper()
	sites, _, err := LoadSites(t.Context(), h.store, h.server.cfg)
	if err != nil {
		t.Fatal(err)
	}
	out := []string{}
	for _, site := range sites {
		out = append(out, site.Type+" "+site.URL+" "+strconv.FormatBool(site.Adult))
	}
	return out
}

func savedSites(sites ...indexer.Site) string {
	raw, _ := json.Marshal(sites)
	return string(raw)
}

func partsOf(body map[string]any) map[string]carriedPart {
	raw, _ := json.Marshal(body["parts"])
	var list []carriedPart
	json.Unmarshal(raw, &list)
	out := map[string]carriedPart{}
	for _, part := range list {
		out[part.ID] = part
	}
	return out
}

var signedIn = map[string]string{
	"anilist.token": jwt, "anilist.expires_at": "4102444800", "anilist.user_id": "7", "anilist.user_name": "tony",
}

func fullPC(t *testing.T, h *harness) {
	t.Helper()
	set(t, h, signedIn)
	set(t, h, map[string]string{
		sitesKey: savedSites(
			indexer.Site{Type: "nyaa", URL: "https://one.example.org"},
			indexer.Site{Type: "nyaa", URL: "https://two.example.org"},
			indexer.Site{Type: "nyaa", URL: "https://two.example.org", Adult: true},
		),
		nameSetting: "Tons", nameFrom: "own", jimakuKey: "jimaku-secret",
		"audio.prefer": "dub", "display.theme": "sakura", "playback.player": "mpv", "playback.anime4k": "true",
		"cache.budget_bytes": "9000000000", "downloads.limit_bytes": "500000", "window.on_close": "tray",
	})
	hold(t, h,
		store.ExportEntry{AnimeID: 1, Status: "CURRENT", Progress: 8, Score: 90},
		store.ExportEntry{AnimeID: 2, Status: "CURRENT", Progress: 2},
		store.ExportEntry{AnimeID: 3, Status: "COMPLETED", Progress: 12, Favourite: true, Note: "good"},
	)
}

func TestThePhoneTakesThePCsSetup(t *testing.T) {
	lab := newCarryLab(t)
	fullPC(t, lab.pc)
	set(t, lab.phone, map[string]string{
		sitesKey: savedSites(
			indexer.Site{Type: "nyaa", URL: "https://mine.example.org"},
			indexer.Site{Type: "nyaa", URL: "https://TWO.example.org/"},
		),
		"display.theme": "tide", "playback.smooth": "true",
	})
	hold(t, lab.phone,
		store.ExportEntry{AnimeID: 1, Status: "CURRENT", Progress: 5, Score: 70},
		store.ExportEntry{AnimeID: 2, Status: "CURRENT", Progress: 6},
		store.ExportEntry{AnimeID: 4, Status: "PAUSED", Progress: 3},
	)

	lab.start(carryTake)
	code := lab.code()
	status, body := lab.enter(strings.ToLower(code), false)
	if status != http.StatusOK || body["carry"] != carryTake || body["allowed"] != false || body["paired"] == "" {
		t.Fatalf("typing the code: %d %v", status, body)
	}
	raw := []byte(`{"code":"` + code + `","confirm":true}`)
	if status, _ := remoteCall(lab.pc, "/api/pair", "s3cret", raw); status != http.StatusForbidden {
		t.Fatalf("another device confirmed the copy: %d", status)
	}
	time.Sleep(10 * carryLook)
	if _, body := lab.phone.call(t, "GET", "/api/carry", ""); body["stage"] != carryWaiting || body["parts"] != nil {
		t.Fatalf("before the PC confirmed: %v", body)
	}
	if status, body := lab.enter(code, true); status != http.StatusOK || body["allowed"] != true {
		t.Fatalf("confirm: %d %v", status, body)
	}

	ready := lab.stage(lab.phone, carryReady)
	if ready["from"] != thisDevice() || ready["code"] != "" {
		t.Errorf("ready: %v", ready)
	}
	want := map[string]carriedPart{
		partSites:   {ID: partSites, Count: 2, On: true},
		partAniList: {ID: partAniList, Name: "tony", On: true},
		partProfile: {ID: partProfile, Name: "Tons", On: true},
		partJimaku:  {ID: partJimaku, On: true},
		partChoices: {ID: partChoices, Count: 2, Replaces: "1"},
		partList:    {ID: partList, Count: 3, Account: true},
	}
	if got := partsOf(ready); !maps.Equal(got, want) {
		t.Errorf("parts:\n got %+v\nwant %+v", got, want)
	}
	if setting(t, lab.phone, "anilist.token") != "" || setting(t, lab.phone, nameSetting) != "" {
		t.Error("something was saved before anything was chosen")
	}

	if failed := lab.apply(lab.phone, setupParts...); len(failed) != 0 {
		t.Fatalf("failed: %v", failed)
	}
	if got := sitesOf(t, lab.phone); !slices.Equal(got, []string{
		"nyaa https://mine.example.org false", "nyaa https://TWO.example.org/ false",
		"nyaa https://one.example.org false", "nyaa https://two.example.org true",
	}) {
		t.Errorf("sites: %v", got)
	}
	for key, want := range map[string]string{
		"anilist.token": jwt, "anilist.user_id": "7", "anilist.user_name": "tony", "anilist.expires_at": "4102444800",
		nameSetting: "Tons", nameFrom: "own", jimakuKey: "jimaku-secret",
		"audio.prefer": "dub", "display.theme": "sakura", "playback.smooth": "true",
	} {
		got := setting(t, lab.phone, key)
		if key == "anilist.expires_at" {
			if at, _ := strconv.ParseInt(got, 10, 64); at < 4102444800-5 || at > 4102444800+5 {
				t.Errorf("%s = %q", key, got)
			}
			continue
		}
		if got != want {
			t.Errorf("%s = %q, want %q", key, got, want)
		}
	}
	prefs, err := lab.phone.store.Prefs(t.Context(), 0)
	if err != nil {
		t.Fatal(err)
	}
	for _, key := range []string{"playback.player", "playback.anime4k", "cache.budget_bytes", "downloads.limit_bytes", "window.on_close"} {
		if prefs.String(key) != store.Defaults[key] {
			t.Errorf("%s came along: %s", key, prefs.String(key))
		}
	}
	if setting(t, lab.phone, accessSetting) != "" {
		t.Error("the PC's access token came along")
	}
	for id, want := range map[int]store.DirtyEntry{
		1: {Status: "CURRENT", Progress: 8, Score: 70}, 2: {Status: "CURRENT", Progress: 6},
		3: {Status: "COMPLETED", Progress: 12}, 4: {Status: "PAUSED", Progress: 3},
	} {
		if e, _ := lab.phone.store.ListEntry(t.Context(), id); e.Status != want.Status || e.Progress != want.Progress || e.Score != want.Score {
			t.Errorf("anime %d: %s %d %d, want %s %d %d", id, e.Status, e.Progress, e.Score, want.Status, want.Progress, want.Score)
		}
	}
	if b, _ := lab.phone.store.Bookmark(t.Context(), 3); !b.Favourite {
		t.Error("the favourite didn't come along")
	}
	if _, body := lab.phone.call(t, "GET", "/api/carry", ""); body["stage"] != "" || body["parts"] != nil {
		t.Errorf("after the copy: %v", body)
	}
	if status, _ := lab.phone.call(t, "POST", "/api/carry/apply", `{"parts":["sites"]}`); status != http.StatusConflict {
		t.Errorf("applied twice: %d", status)
	}
	if status, _ := lab.enter(code, true); status != http.StatusNotFound {
		t.Errorf("the code worked twice: %d", status)
	}

	lab.allow(carryTake)
	for id, part := range partsOf(lab.stage(lab.phone, carryReady)) {
		if !part.Same || part.On || part.Replaces != "" {
			t.Errorf("%s the second time: %+v", id, part)
		}
	}
	for name, text := range map[string]string{"log": lab.logs.String(), "network": lab.wire.String()} {
		for _, secret := range []string{jwt, "jimaku-secret", "s3cret"} {
			if strings.Contains(text, secret) {
				t.Errorf("a secret is readable in the %s", name)
			}
		}
	}
}

func TestThePhoneGivesItsSetup(t *testing.T) {
	lab := newCarryLab(t)
	fullPC(t, lab.phone)
	set(t, lab.pc, map[string]string{
		"anilist.token": "other", "anilist.expires_at": "4102444800", "anilist.user_id": "8", "anilist.user_name": "someone",
		nameSetting: "PC", jimakuKey: "another", "audio.prefer": "dub", "display.theme": "sakura",
	})

	lab.start(carryGive)
	code := lab.code()
	if _, body := lab.enter(code, false); body["carry"] != carryGive || body["allowed"] != false {
		t.Fatalf("typing the code: %v", body)
	}
	time.Sleep(10 * carryLook)
	if _, body := lab.pc.call(t, "GET", "/api/carry", ""); body["stage"] != "" {
		t.Fatalf("the PC took something before it was confirmed: %v", body)
	}
	lab.enter(code, true)
	lab.stage(lab.phone, carrySent)
	ready := lab.stage(lab.pc, carryReady)
	want := map[string]carriedPart{
		partSites:   {ID: partSites, Count: 3, On: true},
		partAniList: {ID: partAniList, Name: "tony", Replaces: "someone"},
		partProfile: {ID: partProfile, Name: "Tons", Replaces: "PC"},
		partJimaku:  {ID: partJimaku, Replaces: "the key you have"},
		partChoices: {ID: partChoices, Same: true},
		partList:    {ID: partList, Count: 3, Account: true, Goes: "someone's AniList"},
	}
	if got := partsOf(ready); !maps.Equal(got, want) {
		t.Errorf("parts:\n got %+v\nwant %+v", got, want)
	}
	if failed := lab.apply(lab.pc, partSites, "unknown"); len(failed) != 0 {
		t.Fatalf("failed: %v", failed)
	}
	if got := sitesOf(t, lab.pc); len(got) != 3 {
		t.Errorf("sites: %v", got)
	}
	if setting(t, lab.pc, "anilist.token") != "other" || setting(t, lab.pc, nameSetting) != "PC" || setting(t, lab.pc, jimakuKey) != "another" {
		t.Error("a part nobody chose was replaced")
	}
	if e, _ := lab.pc.store.ListEntry(t.Context(), 1); e.AnimeID != 0 {
		t.Error("the list came along without being chosen")
	}
}

func TestACopyCodeIsNeverADevicesWayIn(t *testing.T) {
	h := approvalHarness(t, approvalOnce)
	for _, way := range []string{carryTake, carryGive} {
		code, secret := askToCarry(t, h, way)
		app := &nativeApp{h: h, addr: "192.168.1.70:5555", secret: secret}
		for _, sure := range []string{"false", "true"} {
			if rec := h.host(t, "POST", "/api/pair", `{"code":"`+code+`","confirm":`+sure+`}`); rec.Code != http.StatusOK {
				t.Fatalf("%s: %d %s", way, rec.Code, rec.Body)
			}
			if _, out := app.do("GET", "/api/pair/wait"); out["status"] != "expired" || out["token"] != nil {
				t.Errorf("%s, sure %s: a copy's secret paired a device: %v", way, sure, out)
			}
			if status, _ := app.do("GET", "/api/health"); status != http.StatusUnauthorized {
				t.Errorf("%s, sure %s: a copy's secret got in: %d", way, sure, status)
			}
		}
	}
	h.server.carry.clear()

	app := &nativeApp{h: h, addr: "192.168.1.71:5555"}
	code := app.ask(t)
	h.host(t, "POST", "/api/pair", `{"code":"`+code+`","confirm":true}`)
	if _, out := remoteCall(h, "/api/carry/wait", app.secret, nil); out["status"] != "expired" || out["sealed"] != nil {
		t.Errorf("a device's pairing took the setup: %v", out)
	}
	if status, _ := remoteCall(h, "/api/carry/give", app.secret, []byte("x")); status != http.StatusForbidden {
		t.Errorf("a device's pairing gave a setup: %d", status)
	}
	if _, out := app.do("GET", "/api/pair/wait"); out["status"] != "approved" {
		t.Errorf("the pairing itself: %v", out)
	}
}

func TestACopyIsHandedOverOnce(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	h.server.token = "s3cret"
	code, secret := askToCarry(t, h, carryTake)
	if _, out := remoteCall(h, "/api/carry/wait", secret, nil); out["status"] != "waiting" || out["sealed"] != nil {
		t.Fatalf("before the code: %v", out)
	}
	if status, _ := remoteCall(h, "/api/carry/give", secret, []byte("x")); status != http.StatusForbidden {
		t.Errorf("gave through a code that takes: %d", status)
	}
	h.host(t, "POST", "/api/pair", `{"code":"`+code+`","confirm":true}`)
	got := make(chan bool, 8)
	for range cap(got) {
		go func() {
			_, out := remoteCall(h, "/api/carry/wait", secret, nil)
			got <- out["sealed"] != nil
		}()
	}
	times := 0
	for range cap(got) {
		if <-got {
			times++
		}
	}
	if times != 1 {
		t.Errorf("handed over %d times", times)
	}
	if _, out := remoteCall(h, "/api/carry/wait", "", nil); out["status"] != "expired" {
		t.Errorf("with no secret: %v", out)
	}
}

func TestWhoMayAskForACopy(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	good := []byte(`{"way":"take"}`)
	if status, _ := remoteCall(h, "/api/carry/ask", "", good); status != http.StatusServiceUnavailable {
		t.Errorf("with no access token: %d", status)
	}
	h.server.token = "s3cret"
	if status, _ := remoteCall(h, "/api/carry/ask", "", good, "Origin", "http://192.168.1.10:4321"); status != http.StatusForbidden {
		t.Errorf("a browser asked: %d", status)
	}
	for _, bad := range []string{`{}`, `{"way":"both"}`} {
		if status, _ := remoteCall(h, "/api/carry/ask", "", []byte(bad)); status != http.StatusBadRequest {
			t.Errorf("%s: %d", bad, status)
		}
	}
	_, begun := remoteCall(h, "/api/carry/ask", "", good)
	for _, bad := range []string{`{}`, `{"key":"AAAA"}`, `{"key":"` + strings.Repeat("A", 43) + `="}`} {
		if status, _ := remoteCall(h, "/api/carry/key", begun["secret"].(string), []byte(bad)); status != http.StatusBadRequest {
			t.Errorf("%s: %d", bad, status)
		}
	}
	for _, p := range h.server.pairs {
		if rec := h.host(t, "POST", "/api/pair", `{"code":"`+p.code+`","confirm":true}`); rec.Code != http.StatusNotFound || p.approved {
			t.Errorf("a copy without a key was allowed: %d", rec.Code)
		}
	}
	_, met := askToCarry(t, h, carryTake)
	_, other, _ := carryKeys()
	again, _ := json.Marshal(map[string]any{"key": other})
	for _, secret := range []string{met, "", "made-up"} {
		if status, _ := remoteCall(h, "/api/carry/key", secret, again); status != http.StatusForbidden {
			t.Errorf("another key for %q: %d", secret, status)
		}
	}
	clear(h.server.pairs)
	for _, path := range []string{"/api/carry", "/api/carry/apply"} {
		if status, _ := remoteCall(h, path, "s3cret", good); status != http.StatusForbidden {
			t.Errorf("another device used %s: %d", path, status)
		}
	}
	first, secret := askToCarry(t, h, carryTake)
	h.server.pairs[secret].created = time.Now().Add(-time.Minute)
	for range pairPerAddr {
		askToCarry(t, h, carryTake)
	}
	if len(h.server.pairs) != pairPerAddr {
		t.Errorf("%d codes for one address", len(h.server.pairs))
	}
	if rec := h.host(t, "POST", "/api/pair", `{"code":"`+first+`"}`); rec.Code != http.StatusNotFound {
		t.Errorf("the oldest code still works: %d", rec.Code)
	}
	h.server.rebind = func(string) error { return nil }
	h.server.cfg.Addr = "127.0.0.1:4321"
	if status, _ := remoteCall(h, "/api/carry/ask", "", good); status != http.StatusForbidden {
		t.Errorf("with network access off: %d", status)
	}
}

func TestACopysCodeRunsOut(t *testing.T) {
	lab := newCarryLab(t)
	lab.start(carryTake)
	code := lab.code()
	if status, _ := lab.enter("AAA-AAA", true); status != http.StatusNotFound {
		t.Errorf("a wrong code: %d", status)
	}
	lab.pc.server.pairMu.Lock()
	for _, p := range lab.pc.server.pairs {
		p.created = time.Now().Add(-pairFor - time.Second)
	}
	lab.pc.server.pairMu.Unlock()
	if status, _ := lab.enter(code, true); status != http.StatusNotFound {
		t.Errorf("an old code: %d", status)
	}
	if body := lab.stage(lab.phone, carryFailed); body["problem"] != errCarryOld.Error() || body["code"] != "" {
		t.Errorf("on the phone: %v", body)
	}
}

func TestAChangedCopyIsRefused(t *testing.T) {
	flip := func(sealed []byte) []byte {
		sealed = bytes.Clone(sealed)
		sealed[len(sealed)/2] ^= 1
		return sealed
	}
	lab := newCarryLab(t)
	fullPC(t, lab.pc)
	lab.onTheBack = func(_ string, body []byte) []byte {
		var told map[string]any
		var sealed struct{ Sealed []byte }
		if json.Unmarshal(body, &told) != nil || json.Unmarshal(body, &sealed) != nil || len(sealed.Sealed) == 0 {
			return body
		}
		told["sealed"] = flip(sealed.Sealed)
		out, _ := json.Marshal(told)
		return out
	}
	lab.allow(carryTake)
	if body := lab.stage(lab.phone, carryFailed); body["problem"] != errNotASetup.Error() || body["parts"] != nil {
		t.Errorf("taking: %v", body)
	}

	given := newCarryLab(t)
	fullPC(t, given.phone)
	given.onTheWay = func(path string, body []byte) []byte {
		if path == "/api/carry/give" {
			return flip(body)
		}
		return body
	}
	given.allow(carryGive)
	if body := given.stage(given.phone, carryFailed); body["problem"] != errCarryOdd.Error() {
		t.Errorf("giving, on the phone: %v", body)
	}
	if body := given.stage(given.pc, carryFailed); body["problem"] != errNotASetup.Error() || body["parts"] != nil {
		t.Errorf("giving, on the PC: %v", body)
	}
}

func TestSomeoneBetweenTwoDevicesShowsInTheCode(t *testing.T) {
	_, between, err := carryKeys()
	if err != nil {
		t.Fatal(err)
	}
	swap := func(body []byte, field string, value []byte) []byte {
		var told map[string]any
		if json.Unmarshal(body, &told) != nil || told[field] == nil {
			return body
		}
		told[field] = value
		out, _ := json.Marshal(told)
		return out
	}

	lab := newCarryLab(t)
	fullPC(t, lab.pc)
	lab.onTheWay = func(path string, body []byte) []byte { return swap(body, "key", between) }
	lab.onTheBack = func(path string, body []byte) []byte {
		return swap(swap(body, "promise", carryPromise(between)), "key", between)
	}
	lab.start(carryTake)
	if status, body := lab.enter(lab.code(), true); status != http.StatusNotFound {
		t.Errorf("the phone's code was taken on the PC: %d %v", status, body)
	}

	late := newCarryLab(t)
	fullPC(t, late.pc)
	late.onTheBack = func(path string, body []byte) []byte { return swap(body, "key", between) }
	late.start(carryTake)
	if body := late.stage(late.phone, carryFailed); body["problem"] != errCarryLost.Error() {
		t.Errorf("a key other than the promised one: %v", body)
	}
}

func TestACancelledCopyStaysCancelled(t *testing.T) {
	lab := newCarryLab(t)
	fullPC(t, lab.phone)
	arrived, cancelled := make(chan struct{}), make(chan struct{})
	lab.onTheWay = func(path string, body []byte) []byte {
		if path == "/api/carry/give" {
			close(arrived)
			<-cancelled
		}
		return body
	}
	lab.allow(carryGive)
	<-arrived
	lab.pc.call(t, "DELETE", "/api/carry", "")
	close(cancelled)
	if body := lab.stage(lab.phone, carryFailed); body["problem"] != errCarryOff.Error() {
		t.Errorf("on the phone: %v", body)
	}
	if _, body := lab.pc.call(t, "GET", "/api/carry", ""); body["stage"] != "" || body["parts"] != nil {
		t.Errorf("on the PC: %v", body)
	}
}

func TestOnlyTheNewestCopyCounts(t *testing.T) {
	lab := newCarryLab(t)
	fullPC(t, lab.pc)
	lab.start(carryTake)
	old := lab.code()
	lab.start(carryTake)
	code := lab.code()
	if code == old {
		t.Fatal("the second copy shows the first one's code")
	}
	lab.enter(old, true)
	time.Sleep(10 * carryLook)
	if _, body := lab.phone.call(t, "GET", "/api/carry", ""); body["stage"] != carryWaiting || body["code"] != code {
		t.Errorf("the first copy's code moved the second: %v", body)
	}
	lab.enter(code, true)
	lab.stage(lab.phone, carryReady)

	lab.phone.server.carry.mu.Lock()
	lab.phone.server.carry.state.changed = time.Now().Add(-carryKept - time.Second)
	lab.phone.server.carry.mu.Unlock()
	if status, _ := lab.phone.call(t, "POST", "/api/carry/apply", `{"parts":["sites"]}`); status != http.StatusConflict {
		t.Errorf("a copy left alone for too long was used: %d", status)
	}
}

func TestACopyThatNeverComesEnds(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	h.server.token = "s3cret"
	code, _ := askToCarry(t, h, carryGive)
	h.host(t, "POST", "/api/pair", `{"code":"`+code+`","confirm":true}`)
	if _, body := h.call(t, "GET", "/api/carry", ""); body["stage"] != carryComing {
		t.Fatalf("after the code: %v", body)
	}
	h.server.carry.mu.Lock()
	h.server.carry.state.changed = time.Now().Add(-carryComes - time.Second)
	h.server.carry.mu.Unlock()
	if _, body := h.call(t, "GET", "/api/carry", ""); body["stage"] != carryFailed || body["problem"] != errCarryLost.Error() {
		t.Errorf("when nothing came: %v", body)
	}
}

func TestAskingAYoruThatCannotAnswer(t *testing.T) {
	lab := newCarryLab(t)
	lab.pc.server.token = ""
	lab.start(carryTake)
	if body := lab.stage(lab.phone, carryFailed); body["problem"] != errCarryAway.Error() {
		t.Errorf("with network access off there: %v", body)
	}
	older := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		send(w, http.StatusUnauthorized, map[string]any{"error": "invalid or missing token"})
	}))
	defer older.Close()
	lab.link = older.URL
	lab.start(carryTake)
	if body := lab.stage(lab.phone, carryFailed); body["problem"] != errCarryLate.Error() {
		t.Errorf("an older Yoru: %v", body)
	}
	for _, base := range []string{"", "192.168.1.10:4321", "https://192.168.1.10:4321", "file:///etc", "http://"} {
		raw, _ := json.Marshal(map[string]string{"base": base, "way": carryTake})
		if status, _ := lab.phone.call(t, "POST", "/api/carry", string(raw)); status != http.StatusBadRequest {
			t.Errorf("%q: %d", base, status)
		}
	}
}

func TestReadingASetup(t *testing.T) {
	if _, err := readSetup([]byte(`{"kind":"yoru.setup","version":2}`)); err != errNewSetup {
		t.Errorf("from a newer Yoru: %v", err)
	}
	for _, bad := range []string{``, `[]`, `{}`, `{"kind":"yoru.library","version":1}`} {
		if _, err := readSetup([]byte(bad)); err != errNotASetup {
			t.Errorf("%q: %v", bad, err)
		}
	}
	setup, err := readSetup([]byte(`{"kind":"yoru.setup","version":1,"later":{},"picture":"javascript:1","name":" A\u0007 "}`))
	if err != nil || setup.Picture != "" || setup.Name != "A" {
		t.Errorf("%+v %v", setup, err)
	}
}

func TestOnlyAWorkingSignInIsCopied(t *testing.T) {
	h := newHarness(t, config.Config{}, anilistFor(t, jwt, 7))
	ctx := t.Context()
	set(t, h, signedIn)
	for _, broken := range []map[string]string{{"anilist.expires_at": "1000"}, {library.AuthErrorSetting: "true"}} {
		set(t, h, broken)
		own, err := h.server.ownSetup(ctx)
		if err != nil || own.AniList != nil {
			t.Errorf("%v was sent along: %v", broken, err)
		}
		parts, err := h.server.setupView(ctx, &carriedSetup{AniList: &carriedAccount{ID: "7", Name: "tony", Token: jwt}})
		if err != nil || parts[0].Same || !parts[0].On {
			t.Errorf("%v: %+v %v, want the working sign-in offered", broken, parts, err)
		}
		set(t, h, map[string]string{"anilist.expires_at": "4102444800", library.AuthErrorSetting: ""})
	}

	for name, account := range map[string]*carriedAccount{
		"run out": {Token: jwt, ExpiresAt: 1000}, "refused": {Token: "nope", ExpiresAt: 4102444800}, "empty": {ExpiresAt: 4102444800},
	} {
		failed := h.server.takeSetup(ctx, &carriedSetup{AniList: account}, []string{partAniList})
		if failed[partAniList] == "" || setting(t, h, "anilist.token") != jwt {
			t.Errorf("%s: %v", name, failed)
		}
	}
}

func TestCopiedSitesAndChoicesAreChecked(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	ctx := t.Context()
	var mine []indexer.Site
	for i := range maxSites - 1 {
		mine = append(mine, indexer.Site{Type: "nyaa", URL: "https://s" + strconv.Itoa(i) + ".example.org"})
	}
	set(t, h, map[string]string{sitesKey: savedSites(mine...), jimakuKey: "mine"})
	setup := &carriedSetup{
		Sites: []indexer.Site{
			{Type: "gopher", URL: "https://a.example.org"}, {Type: "nyaa", URL: "ftp://b.example.org"},
			{Type: "tokyotosho", URL: "https://c.example.org", Adult: true}, {Type: "NYAA", URL: "https://S1.example.org/"},
			{Type: "nyaa", URL: "https://new.example.org"}, {Type: "nyaa", URL: "https://new.example.org/"},
		},
		Choices: map[string]string{
			"access.token": "stolen", "access.lan": "true", "anilist.token": "x", "playback.player": "vlc", "update.auto": "false",
			"display.theme": "nonsense", "display.accent": "red", "release.avoid_groups": strings.Repeat("x", listSettingMax+1),
			"made.up": "1", "display.titles": store.TitleRomaji,
		},
	}
	if changes, _, err := h.server.newChoices(ctx, setup); err != nil || !maps.Equal(changes, map[string]string{"display.titles": store.TitleRomaji}) {
		t.Errorf("choices: %v %v", changes, err)
	}
	if failed := h.server.takeSetup(ctx, setup, []string{partSites, partChoices, partJimaku, partProfile}); len(failed) != 0 {
		t.Fatalf("failed: %v", failed)
	}
	if got := sitesOf(t, h); len(got) != maxSites || got[maxSites-1] != "nyaa https://new.example.org false" {
		t.Errorf("sites: %v", got)
	}
	if setting(t, h, jimakuKey) != "mine" || setting(t, h, accessSetting) != "" {
		t.Error("a part that wasn't in the copy changed something")
	}
	more := &carriedSetup{Sites: []indexer.Site{{Type: "nyaa", URL: "https://more.example.org"}}}
	if failed := h.server.takeSetup(ctx, more, []string{partSites}); !strings.Contains(failed[partSites], "at most") || len(sitesOf(t, h)) != maxSites {
		t.Errorf("over the limit: %v", failed)
	}
}

func TestACopiedListOnlyAdds(t *testing.T) {
	for _, c := range []struct {
		name               string
		held, sent         store.ExportEntry
		status             string
		progress, score, n int
	}{
		{"further", store.ExportEntry{Status: "CURRENT", Progress: 3}, store.ExportEntry{Status: "CURRENT", Progress: 9}, "CURRENT", 9, 0, 1},
		{"behind", store.ExportEntry{Status: "CURRENT", Progress: 9}, store.ExportEntry{Status: "DROPPED", Progress: 3}, "CURRENT", 9, 0, 0},
		{"level", store.ExportEntry{Status: "CURRENT", Progress: 5}, store.ExportEntry{Status: "PAUSED", Progress: 5}, "CURRENT", 5, 0, 0},
		{"finished there", store.ExportEntry{Status: "CURRENT", Progress: 12}, store.ExportEntry{Status: "COMPLETED", Progress: 12}, "COMPLETED", 12, 0, 1},
		{"finished here", store.ExportEntry{Status: "COMPLETED", Progress: 12}, store.ExportEntry{Status: "CURRENT", Progress: 4}, "COMPLETED", 12, 0, 0},
		{"planned here", store.ExportEntry{Status: "PLANNING"}, store.ExportEntry{Status: "CURRENT"}, "CURRENT", 0, 0, 1},
		{"own score", store.ExportEntry{Status: "CURRENT", Progress: 5, Score: 70}, store.ExportEntry{Status: "CURRENT", Progress: 5, Score: 90}, "CURRENT", 5, 70, 0},
		{"new score", store.ExportEntry{Status: "CURRENT", Progress: 5}, store.ExportEntry{Status: "CURRENT", Progress: 5, Score: 90}, "CURRENT", 5, 90, 1},
		{"nonsense", store.ExportEntry{Status: "CURRENT", Progress: 5}, store.ExportEntry{Status: "EATEN", Progress: -4, Score: -1}, "CURRENT", 5, 0, 0},
	} {
		t.Run(c.name, func(t *testing.T) {
			h := newHarness(t, config.Config{}, nil)
			ctx := t.Context()
			c.held.AnimeID, c.sent.AnimeID = 5, 5
			hold(t, h, c.held)
			setup := &carriedSetup{Entries: []store.ExportEntry{c.sent, {AnimeID: 0, Status: "CURRENT"}}}
			if _, fresh, err := h.server.mergedEntries(ctx, setup); err != nil || fresh != c.n {
				t.Errorf("%d new, want %d (%v)", fresh, c.n, err)
			}
			if failed := h.server.takeSetup(ctx, setup, []string{partList}); len(failed) != 0 {
				t.Fatal(failed)
			}
			e, _ := h.store.ListEntry(ctx, 5)
			if e.Status != c.status || e.Progress != c.progress || e.Score != c.score {
				t.Errorf("%s %d %d, want %s %d %d", e.Status, e.Progress, e.Score, c.status, c.progress, c.score)
			}
			if _, fresh, _ := h.server.mergedEntries(ctx, setup); fresh != 0 {
				t.Errorf("%d still new after the copy", fresh)
			}
		})
	}
}

func TestAListGoesIntoAnotherAccountOnlyWhenTicked(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	setup := &carriedSetup{Entries: []store.ExportEntry{{AnimeID: 5, Status: "CURRENT", Progress: 4}}}
	ticked := func() bool {
		parts, err := h.server.setupView(t.Context(), setup)
		if err != nil || len(parts) != 1 || parts[0].ID != partList || parts[0].Same {
			t.Fatalf("%+v %v", parts, err)
		}
		return parts[0].On
	}
	if !ticked() {
		t.Error("a list for a device without an account starts unticked")
	}
	set(t, h, signedIn)
	if ticked() {
		t.Error("a list that would go to another AniList starts ticked")
	}
	set(t, h, map[string]string{"anilist.token": "", "mal.token": "mal-secret", "mal.user_name": "rin"})
	if ticked() {
		t.Error("a list that would go to another MyAnimeList starts ticked")
	}
	set(t, h, signedIn)
	if parts, _ := h.server.setupView(t.Context(), setup); parts[0].GoesMAL != "rin's MyAnimeList" ||
		!strings.HasSuffix(parts[0].Goes, "AniList and rin's MyAnimeList") {
		t.Errorf("the list goes to %q", parts[0].Goes)
	}
}

func TestChoicesThatWerePutBackComeAlong(t *testing.T) {
	from, to := newHarness(t, config.Config{}, nil), newHarness(t, config.Config{}, nil)
	set(t, to, map[string]string{"audio.prefer": "dub", "display.accent": "#5865f2", "playback.smooth": "true"})
	setup, err := from.server.ownSetup(t.Context())
	if err != nil {
		t.Fatal(err)
	}
	if setup.Choices["playback.smooth"] != "" {
		t.Error("a choice of its own device came along")
	}
	if failed := to.server.takeSetup(t.Context(), setup, []string{partChoices}); len(failed) != 0 {
		t.Fatal(failed)
	}
	prefs, err := to.store.Prefs(t.Context(), 0)
	if err != nil {
		t.Fatal(err)
	}
	if prefs.String("audio.prefer") != "sub" || prefs.String("display.accent") != "" || !prefs.Bool("playback.smooth") {
		t.Errorf("sound %q, accent %q, smooth %v", prefs.String("audio.prefer"), prefs.String("display.accent"), prefs.Bool("playback.smooth"))
	}
}

func TestACopiedProfileNamesAllItReplaces(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	picture := func(bytes string) string {
		return "data:image/png;base64," + base64.StdEncoding.EncodeToString([]byte(bytes))
	}
	set(t, h, map[string]string{nameSetting: "Mika", avatarSetting: picture("old")})
	for _, c := range []struct {
		setup carriedSetup
		want  string
	}{
		{carriedSetup{Name: "Rin", Picture: picture("new")}, "Mika and your picture"},
		{carriedSetup{Name: "Rin"}, "Mika"},
		{carriedSetup{Name: "Mika", Picture: picture("new")}, "your picture"},
	} {
		if parts, err := h.server.setupView(t.Context(), &c.setup); err != nil || parts[0].Replaces != c.want || parts[0].On {
			t.Errorf("%+v %v, want it to replace %q", parts, err, c.want)
		}
	}
}

func TestACopiedListIsNotSentBackToTheSameAccount(t *testing.T) {
	listed := `{"data":{"MediaListCollection":{"hasNextChunk":false,"lists":[{"entries":[
		{"id":900,"mediaId":5,"status":"CURRENT","score":80,"progress":4,"updatedAt":1700000000,
		 "media":{"id":5,"title":{"romaji":"Listed"}}}]}]}}}`
	h := newHarness(t, config.Config{}, func(w http.ResponseWriter, r *http.Request) {
		body, _ := io.ReadAll(r.Body)
		switch {
		case strings.Contains(string(body), "mutation"):
			t.Errorf("the copy was sent to AniList: %s", body)
			io.WriteString(w, `{"data":{}}`)
		case strings.Contains(string(body), "MediaListCollection"):
			io.WriteString(w, listed)
		default:
			io.WriteString(w, `{"data":{}}`)
		}
	})
	ctx := t.Context()
	set(t, h, signedIn)
	h.server.anilist.SetToken(jwt)
	setup := &carriedSetup{Entries: []store.ExportEntry{{AnimeID: 5, Status: "CURRENT", Progress: 4, Score: 80}}}
	if failed := h.server.takeSetup(ctx, setup, []string{partList}); len(failed) != 0 {
		t.Fatal(failed)
	}
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	if _, err := library.NewSync(h.store, h.server.anilist, log).Run(ctx); err != nil {
		t.Fatal(err)
	}
	if e, _ := h.store.ListEntry(ctx, 5); e.Dirty || e.ID != 900 || e.Progress != 4 {
		t.Errorf("after the sync: %+v", e)
	}
}
