package server

import (
	"io"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync/atomic"
	"testing"

	"yoru/internal/config"
	"yoru/internal/mal"
)

func TestMALCallbackChecksTheStateOnce(t *testing.T) {
	var exchanges atomic.Int32
	malSrv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if strings.HasSuffix(r.URL.Path, "/token") {
			exchanges.Add(1)
			io.WriteString(w, `{"access_token":"acc","refresh_token":"ref","expires_in":3600}`)
			return
		}
		io.WriteString(w, `{"id":1,"name":"tony"}`)
	}))
	t.Cleanup(malSrv.Close)
	h := newHarness(t, config.Config{Addr: "127.0.0.1:4321"}, nil, func(d *Deps) {
		d.MAL = mal.New(d.Log, mal.WithAPI(malSrv.URL), mal.WithOAuthBase(malSrv.URL),
			mal.WithCredentials("id", ""), mal.WithoutRateLimit())
	})
	ctx := t.Context()
	const expired = "/settings?tab=Accounts&failed=mal&why=expired"
	callback := func(state string) string {
		res, _ := h.do(t, "GET", "/mal/callback?state="+state+"&code=c")
		return res.Header.Get("Location")
	}

	if to := callback(""); to != expired {
		t.Fatalf("no stored state: sent to %q", to)
	}
	h.store.SetSettings(ctx, map[string]string{"mal.state": "s", "mal.verifier.token": "v"})
	if to := callback("wrong"); to != expired {
		t.Fatalf("wrong state: sent to %q", to)
	}
	if n := exchanges.Load(); n != 0 {
		t.Fatalf("%d code exchanges before a matching state, want none", n)
	}

	if to := callback("s"); to != "/settings?connected=mal" {
		t.Fatalf("matching state: sent to %q", to)
	}
	if tok, _ := h.store.Setting(ctx, "mal.token"); tok != "acc" {
		t.Fatalf("stored token = %q", tok)
	}
	if to := callback("s"); to != expired {
		t.Fatalf("replayed callback: sent to %q", to)
	}
	if n := exchanges.Load(); n != 1 {
		t.Fatalf("%d code exchanges, want the one", n)
	}
}
