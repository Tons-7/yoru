package server

import (
	"bytes"
	"encoding/json"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"

	"yoru/internal/config"
	"yoru/internal/owner"
	"yoru/internal/store"
)

const appSecret = "0123456789abcdef0123456789abcdef"

func phoneHarness(t *testing.T, value string, set bool) (*harness, *bytes.Buffer) {
	t.Helper()
	said := &bytes.Buffer{}
	h := newHarness(t, config.Config{Addr: "127.0.0.1:4321"}, nil, func(d *Deps) {
		d.Owner = owner.Read("android", func(string) (string, bool) { return value, set })
		d.Log = slog.New(slog.NewTextHandler(said, &slog.HandlerOptions{Level: slog.LevelDebug}))
	})
	h.server.token = "s3cret"
	return h, said
}

func (h *harness) aside(method, target string, header map[string]string) *httptest.ResponseRecorder {
	req := httptest.NewRequest(method, target, nil)
	req.RemoteAddr, req.Host = "127.0.0.1:5555", "127.0.0.1:4321"
	for name, value := range header {
		req.Header.Set(name, value)
	}
	rec := httptest.NewRecorder()
	h.handler.ServeHTTP(rec, req)
	return rec
}

func oneFilm(t *testing.T, h *harness) string {
	t.Helper()
	file := filepath.Join(t.TempDir(), "Show - 03.mkv")
	if err := os.WriteFile(file, []byte("0123456789abcdef"), 0o644); err != nil {
		t.Fatal(err)
	}
	if _, err := h.store.SaveLocalFiles(t.Context(), 1, []store.LocalFile{{Path: file, Size: 16, Modified: 1}}); err != nil {
		t.Fatal(err)
	}
	files, _ := h.store.LocalFiles(t.Context(), 0, true, store.Paging{Page: 1, PerPage: 10})
	if len(files.Items) != 1 {
		t.Fatalf("%d films", len(files.Items))
	}
	return "/api/local/" + strconv.Itoa(files.Items[0].ID) + "/stream"
}

func TestAnotherAppOnThePhoneIsNotTheOwner(t *testing.T) {
	h, said := phoneHarness(t, appSecret, true)
	film := oneFilm(t, h)
	for name, header := range map[string]map[string]string{
		"no secret":           nil,
		"wrong secret":        {owner.Header: strings.Repeat("x", len(appSecret))},
		"half a secret":       {owner.Header: appSecret[:16]},
		"a made up forwarder": {"X-Forwarded-For": "192.168.1.5"},
	} {
		for _, target := range []string{"/api/health", "/api/access", "/api/changes", "/api/library", "/api/art?u=x", film} {
			if rec := h.aside("GET", target, header); rec.Code != http.StatusUnauthorized || strings.Contains(rec.Body.String(), "s3cret") {
				t.Errorf("%s: %s answered %d, want 401", name, target, rec.Code)
			}
		}
		if rec := h.aside("POST", "/api/access/rotate", header); rec.Code != http.StatusUnauthorized {
			t.Errorf("%s: an owner's switch answered %d, want 401", name, rec.Code)
		}
	}
	paired := map[string]string{"Authorization": "Bearer s3cret"}
	if rec := h.aside("POST", "/api/access/rotate", paired); rec.Code != http.StatusForbidden {
		t.Errorf("a paired app used an owner's switch: %d, want 403", rec.Code)
	}
	if strings.Contains(said.String(), appSecret) {
		t.Error("the secret is in the log")
	}
}

func TestTheAppWithItsSecretIsTheOwner(t *testing.T) {
	h, said := phoneHarness(t, appSecret, true)
	mine := map[string]string{owner.Header: appSecret}
	if rec := h.aside("GET", oneFilm(t, h), mine); rec.Code != http.StatusOK || rec.Body.String() != "0123456789abcdef" {
		t.Errorf("the film: %d, %q", rec.Code, rec.Body.String())
	}
	if rec := h.aside("GET", "/api/changes", mine); rec.Code != http.StatusOK || !strings.Contains(rec.Body.String(), `"devices"`) {
		t.Errorf("the changes: %d, %s", rec.Code, rec.Body.String())
	}
	if rec := h.aside("GET", "/api/access", mine); !strings.Contains(rec.Body.String(), `"host":true`) {
		t.Errorf("the app is not the owner: %s", rec.Body.String())
	}
	if rec := h.aside("POST", "/api/access/rotate", mine); rec.Code != http.StatusOK {
		t.Errorf("an owner's switch: %d", rec.Code)
	}
	if strings.Contains(said.String(), appSecret) || !strings.Contains(said.String(), "/api/changes") {
		t.Error("the log misses the requests or holds the secret")
	}
}

func TestThePhonePlaysWhatIsStillDownloading(t *testing.T) {
	h, eng := watchHarnessWith(t)
	h.server.owner = owner.Read("android", func(string) (string, bool) { return appSecret, true })
	req := httptest.NewRequest("POST", "/api/watch/open", strings.NewReader(watchBody(eng.url, "")))
	req.Host, req.RemoteAddr = "127.0.0.1:4321", "127.0.0.1:5555"
	req.Header.Set(owner.Header, appSecret)
	rec := httptest.NewRecorder()
	h.handler.ServeHTTP(rec, req)
	var out struct{ URL string }
	if err := json.NewDecoder(rec.Body).Decode(&out); err != nil || rec.Code != http.StatusOK {
		t.Fatalf("open answered %d: %v", rec.Code, err)
	}
	link, err := url.Parse(out.URL)
	if err != nil || link.Host != "127.0.0.1:4321" || !strings.HasPrefix(link.Path, "/x/") {
		t.Fatalf("the phone was sent to %q, where its engine refuses it", out.URL)
	}
	part := h.aside("GET", link.EscapedPath(), map[string]string{"Range": "bytes=4-7", owner.Header: appSecret})
	if part.Code != http.StatusPartialContent || part.Body.String() != "4567" {
		t.Errorf("the film: %d, %q", part.Code, part.Body.String())
	}
}

func TestAnotherAppOnThePhonePlaysAHandedLink(t *testing.T) {
	h, _ := phoneHarness(t, appSecret, true)
	h.server.OnRebind(func(string) error { return nil })
	req := httptest.NewRequest("POST", "/api/stream/external", strings.NewReader(`{"source":"`+oneFilm(t, h)+`"}`))
	req.Host, req.RemoteAddr = "127.0.0.1:4321", "127.0.0.1:5555"
	req.Header.Set(owner.Header, appSecret)
	rec := httptest.NewRecorder()
	h.handler.ServeHTTP(rec, req)
	var out struct{ URL string }
	if err := json.NewDecoder(rec.Body).Decode(&out); err != nil || rec.Code != http.StatusOK {
		t.Fatalf("the link answered %d: %v", rec.Code, err)
	}
	link, err := url.Parse(out.URL)
	if err != nil || link.Host != "127.0.0.1:4321" {
		t.Fatalf("the other app was sent to %q", out.URL)
	}
	mine := map[string]string{owner.Header: appSecret}
	phase := func() string {
		var now struct{ Phase string }
		json.NewDecoder(h.aside("GET", "/api/stream/external", mine).Body).Decode(&now)
		return now.Phase
	}
	if phase() != "over" {
		t.Errorf("before anything reads it: %q", phase())
	}
	got := h.aside("GET", link.EscapedPath(), nil)
	if phase() != "playing" {
		t.Errorf("while the other app reads: %q", phase())
	}
	for _, l := range h.server.links {
		l.open++
		l.sentAt.Store(time.Now().Add(-time.Hour).Unix())
	}
	if phase() != "paused" {
		t.Errorf("held open without reading: %q", phase())
	}
	for _, l := range h.server.links {
		l.open--
	}
	if phase() != "over" {
		t.Errorf("once the other app is gone: %q", phase())
	}
	if rec := h.aside("GET", "/api/stream/external", nil); rec.Code == http.StatusOK {
		t.Error("another app learned what is read")
	}
	if got.Code != http.StatusOK || got.Body.String() != "0123456789abcdef" || got.Header().Get("Content-Type") != "video/x-matroska" {
		t.Errorf("the other app got %d, %q as %q", got.Code, got.Body.String(), got.Header().Get("Content-Type"))
	}
	if rec := h.aside("GET", "/x/made-up/a.mkv", nil); rec.Code != http.StatusForbidden || !strings.Contains(rec.Body.String(), "expired") {
		t.Errorf("a made up link answered %d", rec.Code)
	}
	if rec := h.aside("POST", link.EscapedPath(), nil); rec.Code == http.StatusOK {
		t.Error("the link took something in")
	}
}

func TestAPhoneServerWithoutASecretRefusesEverybody(t *testing.T) {
	for name, value := range map[string]string{"none": "", "short": "abc"} {
		h, _ := phoneHarness(t, value, name != "none")
		for _, header := range []map[string]string{nil, {owner.Header: value}, {owner.Header: appSecret}} {
			if rec := h.aside("GET", "/api/access", header); rec.Code != http.StatusUnauthorized {
				t.Errorf("%s: %d, want 401", name, rec.Code)
			}
		}
	}
}

func TestAStrangerOnThePhoneMeetsTheSameClosedNetworkAsAnyDevice(t *testing.T) {
	h, _ := phoneHarness(t, appSecret, true)
	h.server.OnRebind(func(string) error { return nil })
	if rec := h.aside("GET", "/api/access", map[string]string{"Authorization": "Bearer s3cret"}); rec.Code != http.StatusForbidden {
		t.Errorf("a stranger with the network off: %d, want 403", rec.Code)
	}
	if rec := h.aside("GET", "/api/access", map[string]string{owner.Header: appSecret}); rec.Code != http.StatusOK {
		t.Errorf("the owner with the network off: %d, want 200", rec.Code)
	}
}

func TestThePhonesBrowserOnlyFinishesASignIn(t *testing.T) {
	h, _ := phoneHarness(t, appSecret, true)
	h.server.OnRebind(func(string) error { return nil })
	ctx := t.Context()
	h.store.SetSetting(ctx, "anilist.client_id", "1")
	mine := map[string]string{owner.Header: appSecret}
	browser := map[string]string{"Accept": "text/html", "Sec-Fetch-Site": "cross-site", "Sec-Fetch-Mode": "navigate", "Sec-Fetch-Dest": "document"}

	for _, target := range []string{"/api/auth/login?from=app", "/api/mal/auth/login", "/api/access", "/settings", "/"} {
		if rec := h.aside("GET", target, browser); rec.Code != http.StatusForbidden {
			t.Errorf("the browser got %s: %d, want 403", target, rec.Code)
		}
	}
	begun := h.aside("GET", "/api/auth/login?from=app", mine)
	state, _ := h.store.Setting(ctx, "anilist.state")
	if to := begun.Header().Get("Location"); begun.Code != http.StatusFound || state == "" || !strings.Contains(to, state) {
		t.Fatalf("the app's own sign-in: %d to %q", begun.Code, to)
	}

	back := func(rec *httptest.ResponseRecorder) string { return rec.Header().Get("Location") }
	want := func(why string) string {
		return "intent://signed-in/anilist?why=" + why + "#Intent;scheme=yoru;package=app.yoru.phone;" +
			"S.browser_fallback_url=http%3A%2F%2Flocalhost%3A4321%2Fsigned-in%2Fanilist%3Fwhy%3D" + why + ";end"
	}
	if to := back(h.aside("GET", "/callback?state=guess&code=c", browser)); to != want("expired") {
		t.Errorf("a guessed state went to %q", to)
	}
	if now, _ := h.store.Setting(ctx, "anilist.state"); now != state {
		t.Error("a guessed state ended the real sign-in")
	}
	if to := back(h.aside("GET", "/callback?error=access_denied&state="+state, browser)); to != want("declined") {
		t.Errorf("a declined sign-in went to %q", to)
	}
	page := h.aside("GET", "/signed-in/anilist", browser)
	if page.Code != http.StatusOK || !strings.Contains(page.Body.String(), `href="yoru://signed-in/anilist"`) {
		t.Errorf("the page to go back with: %d", page.Code)
	}

	inside := map[string]string{"Sec-Fetch-Site": "cross-site", "Sec-Fetch-Mode": "no-cors", "Sec-Fetch-Dest": "image"}
	if rec := h.aside("GET", "/callback?state=guess", inside); rec.Code != http.StatusForbidden {
		t.Errorf("a picture on another site: %d, want 403", rec.Code)
	}
	if rec := h.aside("POST", "/callback?state=guess", nil); rec.Code != http.StatusForbidden {
		t.Errorf("a POST from another app: %d, want 403", rec.Code)
	}
}

func TestThePhonesBrowserHandsOverAniListsAnswer(t *testing.T) {
	h, _ := phoneHarness(t, appSecret, true)
	h.server.OnRebind(func(string) error { return nil })
	browser := map[string]string{"Accept": "text/html", "Sec-Fetch-Site": "cross-site", "Sec-Fetch-Mode": "navigate", "Sec-Fetch-Dest": "document"}
	page := map[string]string{"Origin": "http://127.0.0.1:4321", "Sec-Fetch-Site": "same-origin", "Sec-Fetch-Mode": "cors"}
	if rec := h.aside("GET", "/api/auth/login?from=app", map[string]string{owner.Header: appSecret}); rec.Code != http.StatusFound {
		t.Fatalf("the app's own sign-in: %d", rec.Code)
	}
	if rec := h.aside("GET", "/callback", browser); rec.Code != http.StatusOK || !strings.Contains(rec.Body.String(), "access_token") {
		t.Errorf("the page AniList comes back to: %d", rec.Code)
	}
	for name, header := range map[string]map[string]string{
		"another app":  nil,
		"another site": {"Origin": "https://example.org", "Sec-Fetch-Site": "cross-site", "Sec-Fetch-Mode": "cors"},
	} {
		if rec := h.aside("POST", "/callback", header); rec.Code != http.StatusForbidden {
			t.Errorf("%s handed over an answer: %d, want 403", name, rec.Code)
		}
	}
	if rec := h.aside("POST", "/callback", page); rec.Code != http.StatusBadRequest {
		t.Errorf("Yoru's own page without an answer: %d, want 400", rec.Code)
	}
	if rec := h.aside("POST", "/api/auth/token", page); rec.Code != http.StatusForbidden {
		t.Errorf("the browser reached the rest: %d, want 403", rec.Code)
	}
}

func TestTheServerProvesItselfBeforeItIsToldTheSecret(t *testing.T) {
	h, _ := phoneHarness(t, appSecret, true)
	one, two := strings.Repeat("a1", 16), strings.Repeat("b2", 16)
	answer := func(target, ask string) string {
		return h.aside("GET", target, map[string]string{owner.AskHeader: ask}).Header().Get(owner.AnswerHeader)
	}
	if answer("/api/health", one) != h.server.owner.Answer(one) || answer("/api/health", one) == "" {
		t.Error("the app cannot tell its server from another")
	}
	if answer("/api/health", one) == answer("/api/health", two) {
		t.Error("one answer fits two questions")
	}
	if answer("/api/health", "") != "" || answer("/api/health", "secret") != "" || answer("/api/access", one) != "" {
		t.Error("an answer was given without a proper question")
	}
	if rec := h.aside("GET", "/api/health", nil); rec.Header().Get(owner.AnswerHeader) != "" {
		t.Error("an answer was given to nobody's question")
	}
	closed, _ := phoneHarness(t, "", false)
	if rec := closed.aside("GET", "/api/health", map[string]string{owner.AskHeader: one}); rec.Header().Get(owner.AnswerHeader) != "" {
		t.Error("a server without a secret answered")
	}
}

func TestDesktopKeepsTrustingItsOwnComputer(t *testing.T) {
	h := newHarness(t, config.Config{}, nil, func(d *Deps) {
		d.Owner = owner.Read("windows", func(string) (string, bool) { return "", false })
	})
	h.server.token = "s3cret"
	film := oneFilm(t, h)
	for _, target := range []string{"/api/health", "/api/access", "/api/changes", film} {
		rec := h.aside("GET", target, map[string]string{owner.AskHeader: strings.Repeat("a1", 16)})
		if rec.Code != http.StatusOK || rec.Header().Get(owner.AnswerHeader) != "" {
			t.Errorf("%s: %d, want 200 as before", target, rec.Code)
		}
	}
	if rec := h.aside("GET", "/api/access", map[string]string{"X-Forwarded-For": "203.0.113.4"}); rec.Code != http.StatusUnauthorized {
		t.Errorf("through a proxy: %d, want 401 as before", rec.Code)
	}
}

func TestTheChangesOfAPhoneAnswerOverARealConnection(t *testing.T) {
	h, _ := phoneHarness(t, appSecret, true)
	live := httptest.NewServer(h.handler)
	t.Cleanup(live.Close)
	for secret, want := range map[string]int{"": http.StatusUnauthorized, appSecret: http.StatusOK} {
		req, _ := http.NewRequest(http.MethodGet, live.URL+"/api/changes", nil)
		if secret != "" {
			req.Header.Set(owner.Header, secret)
		}
		res, err := live.Client().Do(req)
		if err != nil {
			t.Fatal(err)
		}
		io.Copy(io.Discard, res.Body)
		res.Body.Close()
		if res.StatusCode != want {
			t.Errorf("with %d letters: %d, want %d", len(secret), res.StatusCode, want)
		}
	}
}
