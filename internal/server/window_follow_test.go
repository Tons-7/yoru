package server

import (
	"context"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"yoru/internal/config"
	"yoru/internal/library"
	"yoru/internal/player"
	"yoru/internal/store"
)

type stayingPlayer struct {
	events chan player.Event
	plays  int
}

func (s *stayingPlayer) Play(context.Context, player.Options) error { s.plays++; return nil }
func (s *stayingPlayer) Events() <-chan player.Event                { return s.events }
func (s *stayingPlayer) Stop() {
	if s.plays == 0 {
		return
	}
	select {
	case s.events <- player.Event{Kind: player.EventExit}:
	default:
	}
}

func TestOnlyThePageOnThisComputerClosesThePlayer(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	ctx, dir := t.Context(), t.TempDir()
	if _, err := h.store.ImportList(ctx, []store.Anime{{ID: 9, Romaji: "Show", Synonyms: "[]", Genres: "[]", Episodes: new(12)}},
		nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	var files []store.LocalFile
	for ep := 1; ep <= 2; ep++ {
		path := filepath.Join(dir, fmt.Sprintf("Show - %02d.mkv", ep))
		if err := os.WriteFile(path, make([]byte, 1024), 0o644); err != nil {
			t.Fatal(err)
		}
		files = append(files, store.LocalFile{Path: path, Size: 1024, AnimeID: 9, Episode: ep, Season: 1, Confidence: 1})
	}
	if _, err := h.store.SaveLocalFiles(ctx, 9, files); err != nil {
		t.Fatal(err)
	}
	mpv := &stayingPlayer{events: make(chan player.Event, 1)}
	h.server.playback = library.NewPlayback(h.store, nil, nil, mpv, dir, quiet)

	if _, out := h.call(t, "GET", "/api/player/external", ""); out["shown"] != false {
		t.Errorf("%v before anything played", out)
	}
	for _, body := range []string{
		`{"animeId":9,"episode":2,"external":true,"arrival":"open"}`,
		`{"animeId":9,"episode":1,"external":true,"arrival":"back"}`,
	} {
		if code, out := h.call(t, "POST", "/api/play", body); code != http.StatusOK || out["episode"] != 2.0 || out["player"] != "mpv" || mpv.plays != 1 {
			t.Fatalf("%s: %d %v, %d windows", body, code, out, mpv.plays)
		}
	}
	running := func(when string, want bool) {
		t.Helper()
		if _, out := h.call(t, "GET", "/api/player/external", ""); out["running"] != want || out["shown"] != true || out["episode"] != 2.0 {
			t.Errorf("%s: %v, want running %v on episode 2", when, out, want)
		}
	}

	phone := httptest.NewRequest("POST", "/api/play", strings.NewReader(`{"animeId":9,"episode":2,"arrival":"open"}`))
	phone.Header.Set("Content-Type", "application/json")
	phone.RemoteAddr, phone.Host = "192.168.1.50:5555", "192.168.1.2:4321"
	rec := httptest.NewRecorder()
	h.server.play(rec, phone)
	if rec.Code != http.StatusOK {
		t.Fatalf("the phone: %d %s", rec.Code, rec.Body)
	}
	running("a phone opened the episode", true)
	h.call(t, "POST", "/api/play", `{"animeId":9,"episode":2,"keep":true}`)
	running("the episode was saved to this device", true)
	h.call(t, "POST", "/api/play", `{"animeId":9,"episode":2,"arrival":"open"}`)
	running("the browser here opened the episode", false)
}
