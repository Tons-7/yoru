package server

import (
	"context"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

	"yoru/internal/config"
	"yoru/internal/library"
	"yoru/internal/player"
)

type desktopPlayer struct{ open bool }

func (d *desktopPlayer) Play(context.Context, player.Options) error { return nil }
func (d *desktopPlayer) Events() <-chan player.Event                { return nil }
func (d *desktopPlayer) Stop()                                      {}
func (d *desktopPlayer) Running() bool                              { return d.open }

func TestARestartNamesTheEpisodeInMpvOrVLC(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	mpv, vlc := &desktopPlayer{}, &desktopPlayer{}
	h.server.playback = library.NewPlayback(h.store, nil, nil, mpv, t.TempDir(), slog.New(slog.DiscardHandler)).WithPlayer("vlc", vlc)
	for name, pl := range map[string]*desktopPlayer{"mpv": mpv, "VLC": vlc} {
		pl.open = true
		if why := h.server.busyWith(t.Context()); len(why) != 1 || why[0] != "The open episode stops" {
			t.Errorf("with %s playing: %q", name, why)
		}
		pl.open = false
		if why := h.server.busyWith(t.Context()); len(why) != 0 {
			t.Errorf("with %s closed: %q", name, why)
		}
	}
}

func TestExitNamesWhatPlaysOutsideTheBrowser(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	mpv := &desktopPlayer{}
	h.server.playback = library.NewPlayback(h.store, nil, nil, mpv, t.TempDir(), slog.New(slog.DiscardHandler))
	devices := func() string {
		t.Helper()
		_, body := h.do(t, "GET", "/api/app/activity")
		var names []string
		list, _ := body["watching"].([]any)
		for _, w := range list {
			names = append(names, w.(map[string]any)["device"].(string))
		}
		return strings.Join(names, ", ")
	}
	if got := devices(); got != "" {
		t.Fatalf("with nothing playing: %q", got)
	}
	mpv.open = true
	if got := devices(); got != "The video player on this PC" {
		t.Errorf("with mpv open: %q", got)
	}
	mpv.open = false
	_, done := h.server.serving(httptest.NewRecorder())
	if got := devices(); got != "Another app or TV" {
		t.Errorf("with a TV reading a link: %q", got)
	}
	phone := httptest.NewRequest("POST", "/api/progress", nil)
	phone.RemoteAddr = "192.168.1.50:5555"
	h.server.noteWatching(phone, 1, 3, false)
	if got := devices(); strings.Contains(got, "Another app") || got == "" {
		t.Errorf("a phone that casts is listed twice: %q", got)
	}
	done()
}

func TestARestartForAnUpdateKnowsWhatItInterrupts(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	ctx := context.Background()
	if why := h.server.busyWith(ctx); len(why) != 0 {
		t.Fatalf("a fresh Yoru is busy with %q", why)
	}
	if !h.server.autoUpdates(ctx) {
		t.Fatal("automatic updates are off on a fresh Yoru")
	}

	openRoom(t, h)
	if why := strings.Join(h.server.busyWith(ctx), "; "); !strings.Contains(why, "room") {
		t.Errorf("with a watch-together room open: %q", why)
	}
	h.server.togetherMu.Lock()
	delete(h.server.rooms, "abc123")
	h.server.togetherMu.Unlock()

	phone := httptest.NewRequest("POST", "/api/progress", nil)
	phone.RemoteAddr = "192.168.1.50:5555"
	h.server.noteWatching(phone, 1, 3, false)
	if why := strings.Join(h.server.busyWith(ctx), "; "); !strings.Contains(why, "device") {
		t.Errorf("with a phone playing: %q", why)
	}
	h.server.noteWatching(phone, 1, 3, true)
	if why := h.server.busyWith(ctx); len(why) != 0 {
		t.Errorf("with everything stopped: %q", why)
	}

	if code, _ := h.call(t, "POST", "/api/prefs", `{"key":"update.auto","value":"false"}`); code != http.StatusOK {
		t.Fatalf("turning automatic updates off answered %d", code)
	}
	if h.server.autoUpdates(ctx) {
		t.Error("turned off, yet on")
	}
}
