package server

import (
	"html"
	"io"
	"net/http"
	"net/url"
	"regexp"
	"strings"
	"testing"
	"time"

	"yoru/internal/config"
)

var appHref = regexp.MustCompile(`href="(yoru://connect[^"]*)"`)

func scan(t *testing.T, d *device) (page string, link url.Values) {
	t.Helper()
	res := d.get("/?token=s3cret", true)
	body, _ := io.ReadAll(res.Body)
	m := appHref.FindStringSubmatch(string(body))
	if m == nil {
		return string(body), nil
	}
	u, err := url.Parse(html.UnescapeString(m[1]))
	if err != nil {
		t.Fatal(err)
	}
	return string(body), u.Query()
}

func TestAScannedCodeConnectsTheAppWithoutTyping(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	h.server.token = "s3cret"
	phone := newDevice(t, h)
	phone.addr = "192.168.1.60:5555"
	page, link := scan(t, phone)
	if link.Get("pc") != "192.168.1.10:4321" || link.Get("key") == "" {
		t.Fatalf("the link: %v in %.300s", link, page)
	}
	if strings.Contains(link.Encode(), "s3cret") {
		t.Errorf("the app's link carries the lasting token: %v", link)
	}
	if !strings.Contains(page, `href="/"`) {
		t.Error("no way on in the browser")
	}
	if _, again := scan(t, phone); again.Get("key") != link.Get("key") || len(h.server.pairs) != 1 {
		t.Errorf("a reload made another key: %v, %d kept", again, len(h.server.pairs))
	}
	app := &nativeApp{h: h, addr: "192.168.1.60:7777", secret: link.Get("key")}
	_, out := app.do("GET", "/api/pair/wait")
	if out["status"] != "approved" || out["token"] != "s3cret" || out["device"] == "" {
		t.Fatalf("the app with the key: %v", out)
	}
	if _, out := app.do("GET", "/api/pair/wait"); out["status"] != "expired" || out["token"] != nil {
		t.Errorf("the key worked twice: %v", out)
	}
	if res := phone.get("/", true); res.StatusCode != http.StatusOK || appHref.MatchString(read(res)) {
		t.Errorf("the browser after choosing it: %d", res.StatusCode)
	}
}

func read(res *http.Response) string {
	body, _ := io.ReadAll(res.Body)
	return string(body)
}

func TestALargeTabletIsOfferedTheAppToo(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	h.server.token = "s3cret"
	tablet := newDevice(t, h)
	tablet.ua = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36"
	page, link := scan(t, tablet)
	if link.Get("pc") == "" || link.Get("key") == "" {
		t.Errorf("the link: %v", link)
	}
	if !strings.Contains(page, "if(!navigator.maxTouchPoints)location.replace('/')") {
		t.Error("a Linux PC without touch is held up by the question")
	}
}

func TestAScannedKeyRunsOut(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	h.server.token = "s3cret"
	_, link := scan(t, newDevice(t, h))
	h.server.pairs[link.Get("key")].created = time.Now().Add(-pairFor - time.Second)
	app := &nativeApp{h: h, addr: phone, secret: link.Get("key")}
	if _, out := app.do("GET", "/api/pair/wait"); out["status"] != "expired" || out["token"] != nil {
		t.Errorf("an old key: %v", out)
	}
}

func TestOnlyAPhoneAtHomeIsOfferedTheApp(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	h.server.token = "s3cret"
	iphone := newDevice(t, h)
	iphone.ua = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 Mobile Safari/604.1"
	away := newDevice(t, h)
	away.addr = "203.0.113.9:5555"
	for name, d := range map[string]*device{"an iPhone": iphone, "a phone away from home": away} {
		if _, link := scan(t, d); link != nil {
			t.Errorf("%s was offered the app: %v", name, link)
		}
	}
	wrong := newDevice(t, h)
	if res := wrong.get("/?token=wrong", true); res.StatusCode != http.StatusUnauthorized || appHref.MatchString(read(res)) {
		t.Errorf("a wrong token: %d", res.StatusCode)
	}
	deep := newDevice(t, h)
	if appHref.MatchString(read(deep.get("/watch/1?token=s3cret", true))) {
		t.Error("a link to a page was held up by the question")
	}
	if len(h.server.pairs) != 1 {
		t.Errorf("keys were made for nobody: %d", len(h.server.pairs))
	}
}

func TestWithApprovalOnAScanStillNeedsTheHost(t *testing.T) {
	h := approvalHarness(t, approvalOnce)
	page, link := scan(t, newDevice(t, h))
	if link.Get("pc") == "" || link.Has("key") || !strings.Contains(page, "Waiting for the host") {
		t.Fatalf("the waiting page: %v in %.300s", link, page)
	}
	open := approvalHarness(t, approvalOff)
	_, link = scan(t, newDevice(t, open))
	open.server.approvals.mode = approvalOnce
	app := &nativeApp{h: open, addr: phone, secret: link.Get("key")}
	if _, out := app.do("GET", "/api/pair/wait"); out["status"] != "expired" || out["token"] != nil {
		t.Errorf("a key from before approval was turned on: %v", out)
	}
}
