package server

import (
	"fmt"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"strings"
	"testing"

	"yoru/internal/config"
	"yoru/internal/deps"
	"yoru/internal/firewall"
)

func TestAFailedDownloadOfAProgramThatWorksIsForgotten(t *testing.T) {
	failed := func(name string) deps.Progress { return deps.Progress{Component: name, Stage: deps.StageFailed} }
	left := withoutSolved([]deps.Progress{
		failed("ffmpeg"), failed("mpv"), failed("anime4k"), {Component: "flyhigh", Stage: deps.StageDownloading},
	}, []Component{
		{Name: "ffmpeg", Present: true, Version: "8.0"},
		{Name: "mpv", Present: true, Version: "0.40", Latest: "0.41"},
		{Name: "anime4k"},
		{Name: "flyhigh", Present: true},
	})
	var names []string
	for _, p := range left {
		names = append(names, p.Component)
	}
	if len(names) != 3 || names[0] != "mpv" || names[1] != "anime4k" || names[2] != "flyhigh" {
		t.Errorf("left %v, want only what still needs a look", names)
	}
}

func TestSetupTellsTheHostAboutTheFolderAndTheCertificate(t *testing.T) {
	root := t.TempDir()
	t.Setenv("OneDrive", root)
	h := newHarness(t, config.Config{CacheDir: filepath.Join(root, "Yoru", "cache")}, nil)
	h.server.SetTLSProblem("tls_key is missing")
	_, body := h.call(t, "GET", "/api/setup", "")
	if body["synced"] != true || body["tlsProblem"] != "tls_key is missing" {
		t.Errorf("synced %v, tlsProblem %v", body["synced"], body["tlsProblem"])
	}
}

func TestARefusedFirewallChangeIsToldInWords(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	w := httptest.NewRecorder()
	h.server.firewallFailed(w, fmt.Errorf("%w (exit status 1)", firewall.ErrRefused))
	if body := w.Body.String(); w.Code < 400 || !strings.Contains(body, "Windows didn't make the change") || strings.Contains(body, "exit status") {
		t.Errorf("answered %d %s", w.Code, body)
	}
}

func TestAFailedNetworkStartIsNotCalledReachable(t *testing.T) {
	h := newHarness(t, config.Config{Addr: "127.0.0.1:4321"}, nil)
	h.server.OnRebind(func(string) error { return nil })
	h.store.SetSetting(t.Context(), lanSetting, "true")
	if !h.server.bound() {
		t.Fatal("other devices are allowed, yet Yoru says they are not")
	}
	h.server.NetworkFailed()
	if _, out := h.call(t, "GET", "/api/access", ""); out["reachable"] != false || out["listening"] != "127.0.0.1:4321" {
		t.Errorf("after a failed start: reachable %v on %v", out["reachable"], out["listening"])
	}
	if len(h.server.PairingURLs()) != 0 {
		t.Error("pairing links are handed out for a network that is not open")
	}
	phone := httptest.NewRequest(http.MethodGet, "/api/access", nil)
	phone.RemoteAddr = "192.168.1.20:5555"
	w := httptest.NewRecorder()
	h.handler.ServeHTTP(w, phone)
	if w.Code != http.StatusForbidden {
		t.Errorf("a phone was answered %d", w.Code)
	}
	if code, _ := h.call(t, "POST", "/api/access/network", `{"lan":true}`); code != http.StatusOK || !h.server.bound() {
		t.Errorf("turning it on again: %d, reachable %v", code, h.server.bound())
	}
}
