package server

import (
	"encoding/json"
	"io"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"yoru/internal/config"
	"yoru/internal/jimaku"
)

func TestAnEmptyJimakuListIsAskedForAgainSoon(t *testing.T) {
	asked := 0
	site := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		asked++
		io.WriteString(w, "[]")
	}))
	defer site.Close()
	h := newHarness(t, config.Config{}, nil)
	h.server.jimaku = jimaku.NewAt(site.URL, site.Client())
	if err := h.server.store.SetSetting(t.Context(), jimakuKey, "good-key"); err != nil {
		t.Fatal(err)
	}
	full := []jimaku.File{{Name: "a.ass"}}
	for _, c := range []struct {
		name string
		kept jimakuListing
		asks int
	}{
		{"an empty list from just now", jimakuListing{at: time.Now()}, 0},
		{"an empty list from 2 minutes ago", jimakuListing{at: time.Now().Add(-2 * time.Minute)}, 1},
		{"a list with files from 2 minutes ago", jimakuListing{files: full, at: time.Now().Add(-2 * time.Minute)}, 0},
	} {
		asked = 0
		h.server.jimakuFiles["1-1"] = c.kept
		if _, err := h.server.jimakuListFor(t.Context(), 1, 1); err != nil {
			t.Fatal(err)
		}
		if asked != c.asks {
			t.Errorf("%s: asked Jimaku %d times, want %d", c.name, asked, c.asks)
		}
	}
}

func TestJimakuKeyIsKeptSecret(t *testing.T) {
	site := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("Authorization") != "good-key" {
			w.WriteHeader(http.StatusUnauthorized)
			return
		}
		io.WriteString(w, "[]")
	}))
	defer site.Close()
	h := newHarness(t, config.Config{}, nil)
	h.server.jimaku = jimaku.NewAt(site.URL, site.Client())

	if res, out := h.postJSON(t, "/api/jimaku/key", map[string]string{"key": "bad-key"}); res.StatusCode != http.StatusBadRequest {
		t.Errorf("a key Jimaku refuses: HTTP %d %v", res.StatusCode, out)
	}
	if _, out := h.do(t, "GET", "/api/jimaku"); out["set"] != false {
		t.Errorf("after a refused key: %v, want not set", out)
	}
	if res, out := h.postJSON(t, "/api/jimaku/key", map[string]string{"key": "good-key"}); res.StatusCode != http.StatusOK || out["set"] != true {
		t.Fatalf("a good key: HTTP %d %v", res.StatusCode, out)
	}
	if _, out := h.do(t, "GET", "/api/jimaku"); out["set"] != true {
		t.Errorf("after a good key: %v, want set", out)
	}
	code, header, body := h.fetch(t, "GET", "/api/prefs")
	raw, _ := json.Marshal(header)
	if code != http.StatusOK || !strings.Contains(string(body), "effective") || strings.Contains(string(body)+string(raw), "good-key") {
		t.Errorf("the settings answer: HTTP %d, gives the key back or isn't there: %.200s", code, body)
	}
	if _, out := h.postJSON(t, "/api/jimaku/key", map[string]string{"key": ""}); out["set"] != false {
		t.Errorf("forgetting the key: %v", out)
	}
}
