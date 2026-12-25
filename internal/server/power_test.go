package server

import (
	"bytes"
	"context"
	"encoding/json"
	"io"
	"net/http/httptest"
	"testing"
	"time"

	"yoru/internal/config"
)

func TestAnotherDeviceWatchingKeepsTheComputerAwake(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	ctx := context.Background()
	if why := h.server.awakeReason(ctx); why != "" {
		t.Fatalf("awake with nothing going on: %q", why)
	}

	phone := httptest.NewRequest("POST", "/api/progress", nil)
	phone.RemoteAddr = "192.168.1.50:5555"
	h.server.noteWatching(phone, 1, 3, false)
	if why := h.server.awakeReason(ctx); why != "another device is watching" {
		t.Errorf("a phone playing: %q", why)
	}
	if err := h.store.SetSetting(ctx, "power.awake_watching", "false"); err != nil {
		t.Fatal(err)
	}
	if why := h.server.awakeReason(ctx); why != "" {
		t.Errorf("turned off, yet awake: %q", why)
	}
	h.store.SetSetting(ctx, "power.awake_watching", "true")
	h.server.noteWatching(phone, 1, 3, true)
	if why := h.server.awakeReason(ctx); why != "" {
		t.Errorf("the phone stopped, yet awake: %q", why)
	}

	rec := httptest.NewRecorder()
	w, done := h.server.serving(rec)
	if why := h.server.awakeReason(ctx); why != "another device is watching" {
		t.Errorf("a TV casting: %q", why)
	}
	h.server.linkSentAt.Store(time.Now().Add(-10 * time.Minute).Unix())
	if why := h.server.awakeReason(ctx); why != "" {
		t.Errorf("an app left paused for ten minutes: %q", why)
	}
	video := bytes.Repeat([]byte("frame"), 500_000)
	if n, err := io.Copy(w, bytes.NewReader(video)); err != nil || n != int64(len(video)) || !bytes.Equal(rec.Body.Bytes(), video) {
		t.Fatalf("sent %d of %d bytes, %v", rec.Body.Len(), len(video), err)
	}
	if why := h.server.awakeReason(ctx); why != "another device is watching" {
		t.Errorf("the app plays again: %q", why)
	}
	done()
}

func TestNoNetworkIsAnEmptyList(t *testing.T) {
	if b, _ := json.Marshal(describe(nil)); string(b) != "[]" {
		t.Errorf("a computer without a network answers %s", b)
	}
}
