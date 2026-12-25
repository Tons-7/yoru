package server

import (
	"crypto/tls"
	"encoding/json"
	"encoding/xml"
	"errors"
	"log/slog"
	"maps"
	"net/http"
	"net/http/httptest"
	"net/url"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"testing"
	"time"

	qrcode "github.com/yeqown/go-qrcode/v2"

	"yoru/internal/config"
	"yoru/internal/library"
	"yoru/internal/store"
	"yoru/internal/torrent"
	"yoru/internal/transcode"
)

func (h *harness) from(t *testing.T, addr, target string, header http.Header) *http.Response {
	t.Helper()
	req := httptest.NewRequest("GET", target, nil)

	req.Host = "127.0.0.1:4321"
	req.RemoteAddr = addr
	maps.Copy(req.Header, header)

	rec := httptest.NewRecorder()
	h.handler.ServeHTTP(rec, req)
	return rec.Result()
}

func TestAwayFromHome(t *testing.T) {
	for addr, want := range map[string]bool{
		"192.168.1.20": false, "10.0.0.5": false, "127.0.0.1": false, "::1": false, "fe80::1": false, "fd00::5": false,
		"8.8.8.8": true, "2001:4860:4860::8888": true, "": false, "nonsense": false,
	} {
		if got := awayFromHome(addr); got != want {
			t.Errorf("%q away = %v, want %v", addr, got, want)
		}
	}
}

func TestLoopbackNeedsNoToken(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	h.server.token = "s3cret"

	for _, addr := range []string{"127.0.0.1:5555", "[::1]:5555"} {
		if res := h.from(t, addr, "/api/health", nil); res.StatusCode != http.StatusOK {
			t.Errorf("%s: status = %d, want 200", addr, res.StatusCode)
		}
	}
}

func TestRemoteWithoutTokenIsRejected(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	h.server.token = "s3cret"

	res := h.from(t, "192.168.1.50:5555", "/api/health", nil)
	if res.StatusCode != http.StatusUnauthorized {
		t.Fatalf("status = %d, want 401", res.StatusCode)
	}
	if res.Header.Get("WWW-Authenticate") == "" {
		t.Error("no challenge header")
	}
}

func TestRemoteWithWrongTokenIsRejected(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	h.server.token = "s3cret"

	cases := map[string]http.Header{
		"bearer": {"Authorization": {"Bearer wrong"}},
		"cookie": {"Cookie": {accessCookie + "=wrong"}},
	}
	for name, header := range cases {
		if res := h.from(t, "192.168.1.50:5555", "/api/health", header); res.StatusCode != http.StatusUnauthorized {
			t.Errorf("%s: status = %d, want 401", name, res.StatusCode)
		}
	}

	res := h.from(t, "192.168.1.50:5555", "/api/health?token=wrong", nil)
	if res.StatusCode != http.StatusUnauthorized {
		t.Errorf("query: status = %d, want 401", res.StatusCode)
	}
}

func TestRemoteAcceptsEveryTokenChannel(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	h.server.token = "s3cret"

	cases := map[string]struct {
		target string
		header http.Header
	}{
		"bearer": {"/api/health", http.Header{"Authorization": {"Bearer s3cret"}}},
		"cookie": {"/api/health", http.Header{"Cookie": {accessCookie + "=s3cret"}}},
		"query":  {"/api/health?token=s3cret", nil},
	}

	for name, tc := range cases {
		res := h.from(t, "192.168.1.50:5555", tc.target, tc.header)
		if res.StatusCode != http.StatusOK {
			t.Errorf("%s: status = %d, want 200", name, res.StatusCode)
		}
	}
}

func TestQueryTokenSetsCookie(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	h.server.token = "s3cret"

	res := h.from(t, "192.168.1.50:5555", "/api/health?token=s3cret", nil)
	for _, c := range res.Cookies() {
		if c.Name == accessCookie {
			if c.Value != "s3cret" {
				t.Fatalf("cookie value = %q", c.Value)
			}
			if !c.HttpOnly {
				t.Error("pairing cookie should be HttpOnly")
			}
			return
		}
	}
	t.Fatal("no cookie set")
}

func TestOpeningAPageKeepsADevicePaired(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	h.server.token = "s3cret"
	kept := func(target, accept, token string) map[string]int {
		res := h.from(t, "192.168.1.50:5555", target, http.Header{
			"Accept": {accept}, "Cookie": {accessCookie + "=" + token + "; " + deviceCookie + "=mine"},
		})
		out := map[string]int{}
		for _, c := range res.Cookies() {
			out[c.Name+"="+c.Value] = c.MaxAge
		}
		return out
	}
	got := kept("/", "text/html", "s3cret")
	for _, want := range []string{accessCookie + "=s3cret", deviceCookie + "=mine"} {
		if got[want] < 300*24*3600 {
			t.Errorf("%s lasts %d s after a page load; have %v", want, got[want], got)
		}
	}
	if got := kept("/api/health", "application/json", "s3cret"); len(got) != 0 {
		t.Errorf("an API call set %v", got)
	}
	if got := kept("/", "text/html", "old"); got[accessCookie+"=old"] != 0 || got[deviceCookie+"=mine"] != 0 {
		t.Errorf("a device that isn't paired got %v", got)
	}

	h = approvalHarness(t, approvalOnce)
	waiting := newDevice(t, h)
	waiting.get("/?token=s3cret", true)
	if res := waiting.get("/", true); res.StatusCode != http.StatusForbidden || len(res.Cookies()) != 0 {
		t.Errorf("a waiting device got %d with %v", res.StatusCode, res.Cookies())
	}
}

func TestTheSecureNameOpensOverHTTPS(t *testing.T) {
	h := newHarness(t, config.Config{Addr: "0.0.0.0:4321"}, nil)
	h.server.token = "s3cret"
	was := secureName
	t.Cleanup(func() { secureName = was })
	name := ""
	secureName = func(*Server) string { return name }

	open := func(host, target string, change func(*http.Request)) string {
		req := httptest.NewRequest("GET", target, nil)
		req.RemoteAddr, req.Host = "192.168.1.50:5555", host
		req.Header.Set("Accept", "text/html")
		if change != nil {
			change(req)
		}
		rec := httptest.NewRecorder()
		h.handler.ServeHTTP(rec, req)
		if rec.Code == http.StatusTemporaryRedirect {
			return rec.Header().Get("Location")
		}
		return ""
	}
	const host = "myyoru.duckdns.org:4321"
	if got := open(host, "/", nil); got != "" {
		t.Errorf("with no certificate yet, sent to %q", got)
	}
	name = "myyoru.duckdns.org"
	if got := open(host, "/watch/1?token=s3cret", nil); got != "https://"+host+"/watch/1?token=s3cret" {
		t.Errorf("sent to %q", got)
	}
	for what, got := range map[string]string{
		"already secure":     open(host, "/", func(r *http.Request) { r.TLS = &tls.ConnectionState{} }),
		"the plain address":  open("192.168.1.20:4321", "/", nil),
		"another port":       open("myyoru.duckdns.org:8080", "/", nil),
		"an API call":        open(host, "/api/health", func(r *http.Request) { r.Header.Set("Accept", "application/json") }),
		"a player's link":    open(host, "/x/grant/a.mkv", nil),
		"behind a proxy":     open(host, "/", func(r *http.Request) { r.Header.Set("X-Forwarded-Proto", "https") }),
		"a posted form page": open(host, "/", func(r *http.Request) { r.Method = http.MethodPost }),
	} {
		if got != "" {
			t.Errorf("%s was sent to %q", what, got)
		}
	}
}

func TestMissingTokenFailsClosedForRemotes(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	h.server.token = ""

	res := h.from(t, "192.168.1.50:5555", "/api/health", nil)
	if res.StatusCode != http.StatusServiceUnavailable {
		t.Fatalf("status = %d, want 503", res.StatusCode)
	}
}

func TestForeignHostOnLoopbackStillNeedsTheToken(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	h.server.token = "s3cret"

	for _, host := range []string{"evil.example", "yoru.attacker.test:4321"} {
		req := httptest.NewRequest("GET", "/api/access", nil)
		req.RemoteAddr = "127.0.0.1:5555"
		req.Host = host

		rec := httptest.NewRecorder()
		h.handler.ServeHTTP(rec, req)
		if rec.Code != http.StatusUnauthorized {
			t.Errorf("host %q: status = %d, want 401", host, rec.Code)
		}
		if strings.Contains(rec.Body.String(), "s3cret") {
			t.Errorf("host %q: the token was handed out", host)
		}
	}

	for _, host := range []string{"localhost:4321", "127.0.0.1:4321", "[::1]:4321"} {
		req := httptest.NewRequest("GET", "/api/access", nil)
		req.RemoteAddr = "127.0.0.1:5555"
		req.Host = host

		rec := httptest.NewRecorder()
		h.handler.ServeHTTP(rec, req)
		if rec.Code != http.StatusOK {
			t.Errorf("host %q: status = %d, want 200", host, rec.Code)
		}
	}
}

func TestProxiedRequestsAreNotTheHost(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	h.server.token = "s3cret"
	proxied := func(method, path string, mark func(*http.Request), header http.Header) *httptest.ResponseRecorder {
		req := httptest.NewRequest(method, path, nil)
		req.RemoteAddr, req.Host = "127.0.0.1:5555", "127.0.0.1:4321"
		maps.Copy(req.Header, header)
		mark(req)
		rec := httptest.NewRecorder()
		h.handler.ServeHTTP(rec, req)
		return rec
	}
	for name, mark := range map[string]func(*http.Request){
		"X-Forwarded-For": func(r *http.Request) { r.Header.Set("X-Forwarded-For", "203.0.113.4") },
		"Forwarded":       func(r *http.Request) { r.Header.Set("Forwarded", "for=203.0.113.4;proto=https") },
		"Cloudflare":      func(r *http.Request) { r.Header.Set("Cf-Connecting-Ip", "203.0.113.4") },
		"Via":             func(r *http.Request) { r.Header.Set("Via", "1.1 cache") },
		"bare nginx":      func(r *http.Request) { r.Proto, r.ProtoMajor, r.ProtoMinor = "HTTP/1.0", 1, 0 },
	} {
		if rec := proxied("GET", "/api/access", mark, nil); rec.Code != http.StatusUnauthorized || strings.Contains(rec.Body.String(), "s3cret") {
			t.Errorf("%s: status %d without the token, want 401", name, rec.Code)
		}
		token := http.Header{"Authorization": {"Bearer s3cret"}}
		if rec := proxied("POST", "/api/access/rotate", mark, token); rec.Code != http.StatusForbidden {
			t.Errorf("%s: host-only route answered %d to a paired device, want 403", name, rec.Code)
		}
		if rec := proxied("GET", "/api/access", mark, token); !strings.Contains(rec.Body.String(), `"host":false`) {
			t.Errorf("%s: a device through the proxy was told it is the host: %s", name, rec.Body.String())
		}
	}
}

func TestTheHostSeesItsProxy(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	h.server.token = "s3cret"
	relay := func(site, token string) {
		req := httptest.NewRequest("GET", "/api/health", nil)
		req.RemoteAddr, req.Host = "127.0.0.1:5555", "127.0.0.1:4321"
		req.Header.Set("X-Forwarded-For", "203.0.113.4")
		req.Header.Set("X-Forwarded-Host", site)
		req.Header.Set("X-Forwarded-Proto", "https")
		if token != "" {
			req.Header.Set("Authorization", "Bearer "+token)
		}
		h.handler.ServeHTTP(httptest.NewRecorder(), req)
	}
	seen := func() (p struct{ Client, Site string }) {
		var body struct {
			Proxy struct{ Client, Site string } `json:"proxy"`
		}
		if err := json.NewDecoder(h.from(t, "127.0.0.1:5555", "/api/access", nil).Body).Decode(&body); err != nil {
			t.Fatal(err)
		}
		return body.Proxy
	}

	relay("evil.example", "")
	if p := seen(); p.Client != "203.0.113.4" || p.Site != "" {
		t.Errorf("without the token: proxy = %+v, want the client seen and no address", p)
	}
	relay("yoru.example.com", "s3cret")
	if p := seen(); p.Site != "https://yoru.example.com" {
		t.Errorf("proxy = %+v, want https://yoru.example.com from a paired device", p)
	}
}

func TestClientAddrThroughProxies(t *testing.T) {
	for _, c := range []struct {
		name, remote, want string
		header             http.Header
	}{
		{"direct", "192.168.1.50:5555", "192.168.1.50", nil},
		{"nearest entry", "127.0.0.1:1", "203.0.113.4", http.Header{"X-Forwarded-For": {"6.6.6.6, 203.0.113.4"}}},
		{"last header", "127.0.0.1:1", "203.0.113.4", http.Header{"X-Forwarded-For": {"6.6.6.6", "203.0.113.4"}}},

		{"appended entry first", "127.0.0.1:1", "203.0.113.4", http.Header{"X-Real-Ip": {"10.9.9.9"}, "X-Forwarded-For": {"203.0.113.4"}}},
		{"real ip alone", "127.0.0.1:1", "198.51.100.7", http.Header{"X-Real-Ip": {"198.51.100.7"}}},
		{"forwarded v6", "127.0.0.1:1", "2001:db8::1", http.Header{"Forwarded": {`for="[2001:db8::1]:4711";proto=https`}}},
		{"names none", "127.0.0.1:1", "", http.Header{"Via": {"1.1 nginx"}}},
		{"remote proxy names none", "192.168.1.9:1", "192.168.1.9", http.Header{"Via": {"1.1 nas"}}},

		{"forged from the LAN", "192.168.1.9:1", "192.168.1.9", http.Header{"X-Real-Ip": {"10.9.9.9"}}},
	} {
		req := httptest.NewRequest("GET", "/", nil)
		req.RemoteAddr = c.remote
		maps.Copy(req.Header, c.header)
		if got := clientAddr(req); got != c.want {
			t.Errorf("%s: clientAddr = %q, want %q", c.name, got, c.want)
		}
	}
}

func TestStreamOpenRejectsForeignSources(t *testing.T) {
	const engineAddr = "127.0.0.1:3030"
	h := newHarness(t, config.Config{}, nil)
	h.server.playback = library.NewPlayback(h.store, nil, torrent.NewClient("http://"+engineAddr), nil, t.TempDir(),
		slog.New(slog.DiscardHandler))

	h.server.streams = transcode.NewManager("ffmpeg", "ffprobe", t.TempDir(), "libx264", slog.New(slog.DiscardHandler))

	for _, source := range []string{
		"http://169.254.169.254/latest/meta-data/",
		"http://192.168.1.1/admin",
		"file:///etc/passwd",
		`D:\Users\user\Videos\private.mkv`,
		"/etc/shadow",
	} {
		req := httptest.NewRequest("POST", "/api/stream/open?id=1&episode=1&source="+url.QueryEscape(source), nil)
		req.RemoteAddr = "127.0.0.1:5555"
		req.Host = "127.0.0.1:4321"

		rec := httptest.NewRecorder()
		h.handler.ServeHTTP(rec, req)
		if rec.Code != http.StatusBadRequest {
			t.Errorf("source %q: status = %d, want 400", source, rec.Code)
		}
	}

	engine := "http://" + engineAddr + "/torrents/4/stream/2"
	req := httptest.NewRequest("POST", "/api/stream/open?id=1&episode=1&source="+url.QueryEscape(engine), nil)
	req.RemoteAddr = "127.0.0.1:5555"
	req.Host = "127.0.0.1:4321"

	rec := httptest.NewRecorder()
	h.handler.ServeHTTP(rec, req)
	if rec.Code == http.StatusBadRequest {
		t.Errorf("the engine's own stream URL was rejected: %s", rec.Body.String())
	}
}

func TestCrossSitePostsAreRefused(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	post := func(header map[string]string) int {
		req := httptest.NewRequest("POST", "/api/downloads/clear?scope=all", nil)
		req.RemoteAddr = "127.0.0.1:5555"
		req.Host = "127.0.0.1:4321"
		for k, v := range header {
			req.Header.Set(k, v)
		}
		rec := httptest.NewRecorder()
		h.handler.ServeHTTP(rec, req)
		return rec.Code
	}

	for _, header := range []map[string]string{
		{"Origin": "https://evil.example"},
		{"Origin": "null"},
		{"Origin": "http://127.0.0.1:8080"},
		{"Sec-Fetch-Site": "cross-site"},
	} {
		if code := post(header); code != http.StatusForbidden {
			t.Errorf("%v: status %d, want 403", header, code)
		}
	}
	for _, header := range []map[string]string{
		{"Origin": "http://127.0.0.1:4321"},
		{"Sec-Fetch-Site": "same-origin"},
		{},
	} {
		if code := post(header); code == http.StatusForbidden {
			t.Errorf("%v: refused Yoru's own request", header)
		}
	}
}

func TestLoopbackRefusesOtherSitesSubrequests(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	get := func(path string, header map[string]string) *httptest.ResponseRecorder {
		req := httptest.NewRequest(http.MethodGet, path, nil)
		req.RemoteAddr = "127.0.0.1:50000"
		req.Host = "127.0.0.1:4321"
		for k, v := range header {
			req.Header.Set(k, v)
		}
		rec := httptest.NewRecorder()
		h.handler.ServeHTTP(rec, req)
		return rec
	}
	for _, header := range []map[string]string{
		{"Sec-Fetch-Site": "cross-site", "Sec-Fetch-Mode": "no-cors", "Sec-Fetch-Dest": "image"},
		{"Sec-Fetch-Site": "cross-site", "Sec-Fetch-Mode": "navigate", "Sec-Fetch-Dest": "iframe"},
		{"Sec-Fetch-Site": "same-site", "Sec-Fetch-Mode": "cors", "Sec-Fetch-Dest": "empty"},
	} {
		if rec := get("/api/setup", header); rec.Code != http.StatusForbidden {
			t.Errorf("%v: status %d, want 403", header, rec.Code)
		}
	}
	for _, header := range []map[string]string{
		{"Sec-Fetch-Site": "cross-site", "Sec-Fetch-Mode": "navigate", "Sec-Fetch-Dest": "document"},
		{"Sec-Fetch-Site": "same-origin", "Sec-Fetch-Mode": "cors"},
		{"Sec-Fetch-Site": "none", "Sec-Fetch-Mode": "navigate"},
		{},
	} {
		if rec := get("/api/setup", header); rec.Code == http.StatusForbidden {
			t.Errorf("%v: refused", header)
		}
	}
	rec := get("/api/setup", nil)
	if rec.Header().Get("X-Frame-Options") != "DENY" || !strings.Contains(rec.Header().Get("Content-Security-Policy"), "frame-ancestors 'none'") {
		t.Errorf("framing allowed: %v", rec.Header())
	}
}

func TestHostOnlyRoutesRefusePairedDevices(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	h.server.token = "s3cret"
	for _, route := range []struct{ method, path, body string }{
		{"POST", "/api/local/paths", `{"paths":["C:\\"]}`},
		{"POST", "/api/setup/data-dir", `{"path":"\\\\attacker\\share"}`},
		{"GET", "/api/auth/login", ""},
		{"GET", "/api/mal/auth/login", ""},
		{"GET", "/callback?state=x&code=y", ""},
		{"GET", "/mal/callback?state=x&code=y", ""},
		{"POST", "/api/access/network", `{"lan":true}`},
		{"GET", "/api/network", ""},
		{"POST", "/api/trackers", `{}`},
		{"POST", "/api/setup/install/ffmpeg", ""},
		{"POST", "/api/setup/show", `{"which":"cache"}`},
		{"POST", "/api/setup/pick", `{}`},
		{"POST", "/api/update/download", ""},
		{"POST", "/api/update/restart", ""},
		{"POST", "/api/auth/logout", ""},
		{"POST", "/api/auth/token", `{"token":"x"}`},
		{"POST", "/api/mal/auth/logout", ""},
		{"GET", "/api/access/devices", ""},
		{"POST", "/api/access/devices/1", `{}`},
		{"DELETE", "/api/access/devices/1", ""},
		{"POST", "/api/access/approval", `{}`},
		{"GET", "/api/access/https", ""},
		{"POST", "/api/access/https", `{}`},
		{"POST", "/api/access/https/check", ""},
		{"POST", "/api/access/rotate", ""},
		{"GET", "/api/access/firewall", ""},
		{"POST", "/api/access/firewall", ""},
		{"POST", "/api/access/network-settings", `{}`},
		{"GET", "/api/torrent/firewall", ""},
		{"POST", "/api/torrent/firewall", ""},
		{"POST", "/api/app/exit", ""},
		{"POST", "/api/app/show", ""},
		{"GET", "/api/app/activity", ""},
		{"GET", "/api/app/startup", ""},
		{"POST", "/api/app/startup", `{"on":true}`},
		{"POST", "/api/app/start-menu", `{"on":false}`},
		{"GET", "/api/log", ""},
		{"POST", "/api/log/folder", ""},
		{"POST", "/api/open-link", `{}`},
		{"POST", "/api/together", `{}`},
		{"GET", "/api/settings", ""},
		{"PUT", "/api/profile/name", `{}`},
		{"PUT", "/api/profile/avatar", ""},
		{"DELETE", "/api/profile/avatar", ""},
		{"PUT", "/api/sites", `{}`},
		{"POST", "/api/sites/test", `{}`},
		{"POST", "/api/downloads/0123456789abcdef0123456789abcdef01234567/reveal", ""},
		{"POST", "/api/jimaku/key", `{}`},
		{"GET", "/api/backup/full", ""},
		{"POST", "/api/backup/full", ""},
	} {
		req := httptest.NewRequest(route.method, route.path, strings.NewReader(route.body))
		req.RemoteAddr = "192.168.1.50:5555"
		req.Header.Set("Authorization", "Bearer s3cret")
		rec := httptest.NewRecorder()
		h.handler.ServeHTTP(rec, req)
		if rec.Code != http.StatusForbidden {
			t.Errorf("%s %s from a paired device: %d, want 403", route.method, route.path, rec.Code)
		}
	}
}

func TestNetworkOffRefusesPairedDevices(t *testing.T) {
	h := newHarness(t, config.Config{Addr: "127.0.0.1:4321"}, nil)
	h.server.token = "s3cret"
	h.server.rebind = func(string) error { return nil }
	paired := http.Header{"Authorization": {"Bearer s3cret"}}

	h.store.SetSetting(t.Context(), lanSetting, "true")
	if res := h.from(t, "192.168.1.50:5555", "/api/health", paired); res.StatusCode != http.StatusOK {
		t.Fatalf("network on: %d, want 200", res.StatusCode)
	}
	h.store.SetSetting(t.Context(), lanSetting, "false")
	if res := h.from(t, "192.168.1.50:5555", "/api/health", paired); res.StatusCode != http.StatusForbidden {
		t.Fatalf("network off: %d, want 403", res.StatusCode)
	}
	if res := h.from(t, "127.0.0.1:5555", "/api/health", nil); res.StatusCode != http.StatusOK {
		t.Fatalf("host while off: %d, want 200", res.StatusCode)
	}
}

func TestRotateIsLoopbackOnly(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	h.server.token = "s3cret"

	req := httptest.NewRequest("POST", "/api/access/rotate", nil)
	req.RemoteAddr = "192.168.1.50:5555"
	req.Header.Set("Authorization", "Bearer s3cret")

	rec := httptest.NewRecorder()
	h.handler.ServeHTTP(rec, req)

	if rec.Code != http.StatusForbidden {
		t.Fatalf("status = %d, want 403 even with a valid token", rec.Code)
	}
	if h.server.token != "s3cret" {
		t.Error("token was rotated by a remote caller")
	}
}

func TestRotateReplacesTokenAndPersists(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	h.server.token = "s3cret"

	req := httptest.NewRequest("POST", "/api/access/rotate", nil)
	req.RemoteAddr = "127.0.0.1:5555"
	req.Host = "127.0.0.1:4321"
	rec := httptest.NewRecorder()
	h.handler.ServeHTTP(rec, req)

	if rec.Code != http.StatusOK {
		t.Fatalf("status = %d", rec.Code)
	}
	if h.server.token == "s3cret" || h.server.token == "" {
		t.Fatalf("token = %q, want a fresh one", h.server.token)
	}

	saved, _ := h.store.Setting(t.Context(), accessSetting)
	if saved != h.server.token {
		t.Errorf("stored %q, live %q", saved, h.server.token)
	}

	res := h.from(t, "192.168.1.50:5555", "/api/health", http.Header{"Authorization": {"Bearer s3cret"}})
	if res.StatusCode != http.StatusUnauthorized {
		t.Errorf("old token still accepted: %d", res.StatusCode)
	}
}

func TestSettingsRedactsSecrets(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	ctx := t.Context()
	h.store.SetSetting(ctx, "anilist.token", "jwt-here")
	h.store.SetSetting(ctx, accessSetting, "s3cret")

	_, body := h.do(t, "GET", "/api/settings")
	for _, key := range []string{"anilist.token", accessSetting} {
		if _, leaked := body[key]; leaked {
			t.Errorf("%s exposed", key)
		}
	}
	if body["cache.budget_bytes"] == nil {
		t.Error("redaction removed ordinary settings too")
	}

	if got, _ := h.store.Setting(ctx, "anilist.token"); got != "jwt-here" {
		t.Errorf("Setting() = %q, want the stored value", got)
	}
}

func TestSecretClassification(t *testing.T) {
	secret := []string{
		"anilist.token", "access.token", "anilist.client.secret", "anilist.state",
		"anilist.client_secret", "mal.client_secret", "mal.refresh.token",
		"mal.state", "mal.verifier.token", "https.duckdns.token", "jimaku.token", "push.vapid_key", "skips.submitter",
	}

	plain := []string{
		"cache.budget_bytes", "playback.player", "anilist.user_name", "notify.enabled",
		"anilist.client_id", "mal.client_id",
	}

	for _, k := range secret {
		if !store.Secret(k) {
			t.Errorf("%s should be secret", k)
		}
	}
	for _, k := range plain {
		if store.Secret(k) {
			t.Errorf("%s should not be secret", k)
		}
	}
}

func TestQRIsValidScalableSVG(t *testing.T) {
	svg, err := qrSVG("http://192.168.1.50:4321/?token=s3cret")
	if err != nil {
		t.Fatal(err)
	}

	var doc struct {
		XMLName xml.Name `xml:"svg"`
		ViewBox string   `xml:"viewBox,attr"`
		Width   string   `xml:"width,attr"`
	}
	if err := xml.Unmarshal(svg, &doc); err != nil {
		t.Fatalf("not well-formed: %v", err)
	}
	if doc.ViewBox == "" {
		t.Error("no viewBox; the QR would not scale")
	}

	if doc.Width != "" {
		t.Errorf("svg pins width=%q", doc.Width)
	}
	if !strings.Contains(string(svg), "<path") {
		t.Error("no modules drawn")
	}
}

var modulePath = regexp.MustCompile(`M(\d+) (\d+)h1v1h-1z`)

type matrixFunc func(qrcode.Matrix) error

func (f matrixFunc) Write(m qrcode.Matrix) error { return f(m) }
func (f matrixFunc) Close() error                { return nil }

func TestQRRendersModulesAtLibraryCoordinates(t *testing.T) {
	const content = "http://192.168.1.50:4321/?token=s3cret"
	const quiet = 4

	code, err := qrcode.New(content)
	if err != nil {
		t.Fatal(err)
	}

	want := map[[2]int]bool{}
	err = code.Save(matrixFunc(func(m qrcode.Matrix) error {
		m.Iterate(qrcode.IterDirection_ROW, func(x, y int, v qrcode.QRValue) {
			if v.IsSet() {
				want[[2]int{x, y}] = true
			}
		})
		return nil
	}))
	if err != nil {
		t.Fatal(err)
	}
	if len(want) == 0 {
		t.Fatal("encoder produced no dark modules")
	}

	svg, err := qrSVG(content)
	if err != nil {
		t.Fatal(err)
	}

	got := map[[2]int]bool{}
	for _, m := range modulePath.FindAllStringSubmatch(string(svg), -1) {
		x, _ := strconv.Atoi(m[1])
		y, _ := strconv.Atoi(m[2])
		got[[2]int{x - quiet, y - quiet}] = true
	}

	if len(got) != len(want) {
		t.Fatalf("drew %d modules, encoder set %d", len(got), len(want))
	}
	for cell := range want {
		if !got[cell] {
			t.Fatalf("module at column %d row %d not drawn; the matrix is transposed or offset",
				cell[0], cell[1])
		}
	}
}

func TestQRMatrixIsSquareAndAValidSize(t *testing.T) {
	cells, err := qrCells("http://192.168.1.50:4321/?token=s3cret")
	if err != nil {
		t.Fatal(err)
	}

	size := len(cells)
	if size < 21 || size%4 != 1 {
		t.Fatalf("matrix is %d wide, not a valid QR size", size)
	}
	for i, row := range cells {
		if len(row) != size {
			t.Fatalf("row %d has %d columns, want %d", i, len(row), size)
		}
	}

	if !cells[size-8][8] {
		t.Error("dark module missing at row size-8, column 8")
	}
}

func TestLoopbackAddressesAreRecognised(t *testing.T) {
	yes := []string{"127.0.0.1:1", "[::1]:1", "127.0.0.1", "127.5.5.5:80"}
	no := []string{"192.168.1.2:1", "10.0.0.1:1", "[fe80::1]:1", "", "garbage"}

	for _, a := range yes {
		if !isLoopback(a) {
			t.Errorf("%q should be loopback", a)
		}
	}
	for _, a := range no {
		if isLoopback(a) {
			t.Errorf("%q should not be loopback", a)
		}
	}
}

func TestBoundDetectsRemoteReachability(t *testing.T) {
	cases := map[string]bool{
		"127.0.0.1:4321":   false,
		"localhost:4321":   false,
		"0.0.0.0:4321":     true,
		":4321":            true,
		"192.168.1.5:4321": true,
	}
	for addr, want := range cases {
		s := &Server{cfg: config.Config{Addr: addr}}
		if got := s.bound(); got != want {
			t.Errorf("%s: bound = %v, want %v", addr, got, want)
		}
	}
}

type cutWriter struct {
	http.ResponseWriter
	cut bool
}

func (w *cutWriter) SetWriteDeadline(time.Time) error {
	w.cut = true
	return nil
}

func TestTurningOtherDevicesOffClosesTheNetwork(t *testing.T) {
	h := newHarness(t, config.Config{Addr: "127.0.0.1:4321"}, nil)
	var moved []string
	var refuse error
	h.server.rebind = func(addr string) error { moved = append(moved, addr); return refuse }
	h.store.SetSetting(t.Context(), lanSetting, "true")
	open := func(from string) *cutWriter {
		r := httptest.NewRequest(http.MethodGet, "/api/local/1/stream", nil)
		r.RemoteAddr = from
		w := &cutWriter{ResponseWriter: httptest.NewRecorder()}
		t.Cleanup(h.server.remote.track(w, r))
		return w
	}
	phone, here := open("192.168.1.20:5555"), open("127.0.0.1:5555")

	refuse = errors.New("the port is taken")
	if code, _ := h.call(t, "POST", "/api/access/network", `{"lan":false}`); code < 400 {
		t.Errorf("a listener that would not move answered %d", code)
	}
	if v, _ := h.store.Setting(t.Context(), lanSetting); v != "true" || phone.cut {
		t.Errorf("after a failed move: setting %q, phone cut %v; want both left alone", v, phone.cut)
	}

	refuse = nil
	if code, out := h.call(t, "POST", "/api/access/network", `{"lan":false}`); code != http.StatusOK || out["reachable"] != false {
		t.Fatalf("turning it off: %d %v", code, out)
	}
	if moved[len(moved)-1] != "127.0.0.1:4321" {
		t.Errorf("the listener moved to %v, want this PC only", moved)
	}
	if v, _ := h.store.Setting(t.Context(), lanSetting); v != "false" {
		t.Errorf("saved %q, want false", v)
	}
	if !phone.cut {
		t.Error("a phone's open stream was left running")
	}
	if here.cut {
		t.Error("a stream on this PC was cut")
	}
}

func TestOtherDevicesOffWinsOverTheConfigFile(t *testing.T) {
	for _, tc := range []struct{ configured, allowed, want string }{
		{"0.0.0.0:9000", "", "0.0.0.0:9000"},
		{"0.0.0.0:9000", "false", "127.0.0.1:9000"},
		{":9000", "false", "127.0.0.1:9000"},
		{"[::]:9000", "false", "127.0.0.1:9000"},
		{"192.168.1.5:9000", "false", "127.0.0.1:9000"},
		{"127.0.0.1:9000", "false", "127.0.0.1:9000"},
		{"localhost:9000", "false", "localhost:9000"},
		{"[::1]:9000", "false", "[::1]:9000"},
		{"127.0.0.1:9000", "true", "0.0.0.0:9000"},
	} {
		if got := ListenAddr(tc.configured, tc.allowed); got != tc.want {
			t.Errorf("%s with the switch at %q: listens on %s, want %s", tc.configured, tc.allowed, got, tc.want)
		}
	}

	h := newHarness(t, config.Config{Addr: "0.0.0.0:4321"}, nil)
	var moved []string
	h.server.OnRebind(func(addr string) error { moved = append(moved, addr); return nil })
	if _, out := h.call(t, "GET", "/api/access", ""); out["reachable"] != true {
		t.Fatalf("before the switch is touched config.toml decides: %v", out)
	}
	if code, out := h.call(t, "POST", "/api/access/network", `{"lan":false}`); code != http.StatusOK || out["listening"] != "127.0.0.1:4321" {
		t.Fatalf("turning it off: %d %v", code, out)
	}
	if len(moved) != 1 || moved[0] != "127.0.0.1:4321" {
		t.Errorf("the listener moved to %v, want this PC only", moved)
	}
	if _, out := h.call(t, "GET", "/api/access", ""); out["reachable"] != false || out["listening"] != "127.0.0.1:4321" {
		t.Errorf("once off: %v", out)
	}
	if len(h.server.PairingURLs()) != 0 {
		t.Error("pairing links are handed out while other devices are off")
	}
}

func TestAccessNetworkSwitchRefusesOtherDevices(t *testing.T) {
	var moved []string
	s := &Server{
		cfg:    config.Config{Addr: "127.0.0.1:4321"},
		rebind: func(addr string) error { moved = append(moved, addr); return nil },
	}

	if got := LANAddr(s.cfg.Addr); got != "0.0.0.0:4321" {
		t.Fatalf("LANAddr = %q, want the same port on every interface", got)
	}

	w := httptest.NewRecorder()
	r := httptest.NewRequest(http.MethodPost, "/api/access/network", strings.NewReader(`{"lan":true}`))
	r.RemoteAddr = "192.168.1.20:5555"
	hostOnly(s.setAccessNetwork)(w, r)
	if w.Code != http.StatusForbidden {
		t.Errorf("a remote caller got %d, want %d", w.Code, http.StatusForbidden)
	}
	if len(moved) != 0 {
		t.Errorf("the listener moved for a remote caller: %v", moved)
	}
}

func TestAccessNetworkSwitchIsSavedOnlyWhenTheListenerMoved(t *testing.T) {
	h := newHarness(t, config.Config{Addr: "127.0.0.1:4321"}, nil)
	var moved []string
	var refuse error
	h.server.OnRebind(func(addr string) error {
		if refuse != nil {
			return refuse
		}
		moved = append(moved, addr)
		return nil
	})
	saved := func() string {
		v, _ := h.store.Setting(t.Context(), lanSetting)
		return v
	}

	refuse = errors.New("listen tcp 0.0.0.0:4321: bind: Only one usage of each socket address")
	code, out := h.call(t, "POST", "/api/access/network", `{"lan":true}`)
	if msg, _ := out["error"].(string); code != http.StatusConflict || !strings.Contains(msg, "4321") || strings.Contains(msg, "bind") {
		t.Errorf("a port that is taken answered %d %q", code, msg)
	}
	if saved() != "" {
		t.Errorf("saved as %q though nothing moved", saved())
	}

	h.store.SetSetting(t.Context(), lanSetting, "true")
	if code, _ := h.call(t, "POST", "/api/access/network", `{"lan":false}`); code != http.StatusConflict || saved() != "true" {
		t.Errorf("turning it off without moving answered %d, saved %q", code, saved())
	}

	refuse = nil
	phone := httptest.NewRequest("GET", "/api/local/1/stream", nil)
	phone.RemoteAddr = "192.168.1.50:5555"
	aborted := &deadlineRecorder{ResponseRecorder: httptest.NewRecorder()}
	defer h.server.remote.track(aborted, phone)()
	if code, _ := h.call(t, "POST", "/api/access/network", `{"lan":false}`); code != http.StatusOK || saved() != "false" {
		t.Errorf("turning it off answered %d, saved %q", code, saved())
	}
	if !aborted.cut {
		t.Error("a phone's open stream kept going with network access off")
	}
	if want := []string{"127.0.0.1:4321"}; !slices.Equal(moved, want) {
		t.Errorf("listened on %v, want %v", moved, want)
	}
}

type deadlineRecorder struct {
	*httptest.ResponseRecorder
	cut bool
}

func (d *deadlineRecorder) SetWriteDeadline(time.Time) error { d.cut = true; return nil }

func TestAccessNetworkSwitchNeedsAListener(t *testing.T) {
	s := &Server{cfg: config.Config{Addr: "127.0.0.1:4321"}}

	w := httptest.NewRecorder()
	r := httptest.NewRequest(http.MethodPost, "/api/access/network", strings.NewReader(`{"lan":true}`))
	r.RemoteAddr = "127.0.0.1:5555"
	s.setAccessNetwork(w, r)
	if w.Code != http.StatusServiceUnavailable {
		t.Errorf("got %d, want %d", w.Code, http.StatusServiceUnavailable)
	}
}
