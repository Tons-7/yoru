package server

import (
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

	"yoru/internal/config"
)

func TestOnlyWebAddressesOpenInTheBrowser(t *testing.T) {
	var opened []string
	openLink = func(url string) error { opened = append(opened, url); return nil }
	t.Cleanup(func() { openLink = config.OpenLink })

	h := newHarness(t, config.Config{}, nil)
	const page = "https://anilist.co/anime/187316"
	if code, _ := h.call(t, "POST", "/api/open-link", `{"url":"`+page+`"}`); code != http.StatusNoContent {
		t.Fatalf("a web address answered %d", code)
	}
	for _, bad := range []string{`file:///C:/Windows/System32/calc.exe`, `javascript:alert(1)`, `C:\\Windows\\System32\\calc.exe`, `ms-settings:`, `https://`, ``} {
		if code, _ := h.call(t, "POST", "/api/open-link", `{"url":"`+bad+`"}`); code != http.StatusBadRequest {
			t.Errorf("%q answered %d, want 400", bad, code)
		}
	}
	if len(opened) != 1 || opened[0] != page {
		t.Errorf("opened %v, want only the page", opened)
	}
}

func TestAnotherDeviceCannotOpenLinksOnThePC(t *testing.T) {
	opened := false
	openLink = func(string) error { opened = true; return nil }
	t.Cleanup(func() { openLink = config.OpenLink })

	h := newHarness(t, config.Config{}, nil)
	h.server.token = "s3cret"
	req := httptest.NewRequest("POST", "/api/open-link", strings.NewReader(`{"url":"https://anilist.co/"}`))
	req.RemoteAddr = "192.168.1.20:5555"
	req.Header.Set("Authorization", "Bearer s3cret")
	res := httptest.NewRecorder()
	h.handler.ServeHTTP(res, req)
	if res.Code != http.StatusForbidden || opened {
		t.Errorf("a phone got %d and opened=%v, want 403 and nothing opened", res.Code, opened)
	}
}
