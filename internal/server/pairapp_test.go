package server

import (
	"encoding/json"
	"io"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

	"yoru/internal/config"
)

type nativeApp struct {
	h              *harness
	addr           string
	secret         string
	token, device  string
	origin, cookie string
	cookies        int
}

func (a *nativeApp) do(method, target string) (int, map[string]any) {
	req := httptest.NewRequest(method, target, nil)
	req.Host, req.RemoteAddr = "192.168.1.10:4321", a.addr
	req.Header.Set("User-Agent", "Yoru/1.0 (Windows)")
	if bearer := a.token + a.secret; bearer != "" {
		req.Header.Set("Authorization", "Bearer "+bearer)
	}
	if a.device != "" {
		req.AddCookie(&http.Cookie{Name: deviceCookie, Value: a.device})
	}
	if a.cookie != "" {
		req.AddCookie(&http.Cookie{Name: pairCookie, Value: a.cookie})
	}
	if a.origin != "" {
		req.Header.Set("Origin", a.origin)
	}
	rec := httptest.NewRecorder()
	a.h.handler.ServeHTTP(rec, req)
	a.cookies += len(rec.Result().Cookies())
	var out map[string]any
	json.NewDecoder(rec.Body).Decode(&out)
	return rec.Code, out
}

func (a *nativeApp) ask(t *testing.T) string {
	t.Helper()
	code, out := a.do("POST", "/api/pair/ask")
	if code != http.StatusOK {
		t.Fatalf("ask: %d %v", code, out)
	}
	a.secret = out["secret"].(string)
	return out["code"].(string)
}

func TestAnAppPairsWithACode(t *testing.T) {
	for _, mode := range []string{approvalOff, approvalOnce} {
		h := approvalHarness(t, mode)
		app := &nativeApp{h: h, addr: "192.168.1.70:5555"}
		code := app.ask(t)
		if again := app.ask(t); again != code || len(h.server.pairs) != 1 {
			t.Errorf("approval %s: asking again gave %s, then %s", mode, code, again)
		}
		if _, out := app.do("GET", "/api/pair/wait"); out["status"] != "waiting" || out["token"] != nil {
			t.Errorf("approval %s: before the code: %v", mode, out)
		}
		if status, _ := app.do("GET", "/api/health"); status != http.StatusUnauthorized {
			t.Errorf("approval %s: the app got in before pairing: %d", mode, status)
		}
		if rec := h.host(t, "POST", "/api/pair", `{"code":"`+code+`"}`); rec.Code != http.StatusOK ||
			!strings.Contains(rec.Body.String(), "Yoru app on Windows") {
			t.Fatalf("approval %s: entering the code: %d %s", mode, rec.Code, rec.Body)
		}
		_, out := app.do("GET", "/api/pair/wait")
		if out["status"] != "approved" || out["token"] != "s3cret" || out["device"] == "" {
			t.Fatalf("approval %s: after the code: %v", mode, out)
		}
		if _, again := app.do("GET", "/api/pair/wait"); again["status"] != "expired" || again["token"] != nil {
			t.Errorf("approval %s: the token was given twice: %v", mode, again)
		}
		app.secret, app.token, app.device = "", out["token"].(string), out["device"].(string)
		if status, body := app.do("GET", "/api/health"); status != http.StatusOK {
			t.Errorf("approval %s: the paired app is refused: %d %v", mode, status, body)
		}
		if mode == approvalOff {
			h.host(t, "POST", "/api/access/approval", `{"mode":"once"}`)
			status, body := app.do("GET", "/api/health")
			if status != http.StatusForbidden || body["approval"] != "pending" {
				t.Errorf("approval turned on later: %d %v", status, body)
			}
		}
		if app.cookies != 0 {
			t.Errorf("approval %s: an app was given %d cookies", mode, app.cookies)
		}
	}
}

func TestAnAppPairsUnderThePagesRules(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	h.server.token = "s3cret"
	page := &nativeApp{h: h, addr: "192.168.1.70:5555", origin: "http://192.168.1.10:4321"}
	if status, _ := page.do("POST", "/api/pair/ask"); status != http.StatusForbidden {
		t.Errorf("a browser asked: %d", status)
	}
	if rec := h.host(t, "POST", "/api/pair/ask", ""); rec.Code != http.StatusConflict {
		t.Errorf("the host asked: %d", rec.Code)
	}

	first := &nativeApp{h: h, addr: "203.0.113.9:1"}
	code := first.ask(t)
	tv := newDevice(t, h)
	tv.addr = "203.0.113.9:4000"
	shown := pairingCode(t, tv)
	(&nativeApp{h: h, addr: "203.0.113.9:2"}).ask(t)
	fourth := &nativeApp{h: h, addr: "203.0.113.9:3"}
	if status, _ := fourth.do("POST", "/api/pair/ask"); status != http.StatusTooManyRequests {
		t.Errorf("a 4th from one address: %d", status)
	}
	other := newDevice(t, h)
	other.addr = tv.addr
	body, _ := io.ReadAll(other.get("/", true).Body)
	if !strings.Contains(string(body), "Too many devices are waiting") {
		t.Error("apps are not counted with the pages")
	}

	h.host(t, "POST", "/api/pair", `{"code":"`+code+`"}`)
	h.host(t, "POST", "/api/pair", `{"code":"`+shown+`"}`)
	stolen := &nativeApp{h: h, addr: "203.0.113.9:4", cookie: first.secret}
	if _, out := stolen.do("GET", "/api/pair/wait"); out["status"] != "expired" {
		t.Errorf("an app's secret worked as a cookie: %v", out)
	}
	stolen = &nativeApp{h: h, addr: "203.0.113.9:4", secret: tv.cookies[pairCookie]}
	if _, out := stolen.do("GET", "/api/pair/wait"); out["status"] != "expired" || out["token"] != nil {
		t.Errorf("a page's cookie got the token out as text: %v", out)
	}
	if s := waitStatus(t, tv); s != "approved" {
		t.Errorf("the page beside it: %q", s)
	}
	h.host(t, "POST", "/api/access/rotate", "")
	if _, out := first.do("GET", "/api/pair/wait"); out["status"] != "expired" {
		t.Errorf("after a pairing reset: %v", out)
	}
	h.server.token = ""
	late := &nativeApp{h: h, addr: "192.168.1.71:1"}
	if status, _ := late.do("POST", "/api/pair/ask"); status != http.StatusServiceUnavailable {
		t.Errorf("with no token to give: %d", status)
	}
}
