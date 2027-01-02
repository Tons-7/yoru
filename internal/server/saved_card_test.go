package server

import (
	"net/http"
	"testing"

	"yoru/internal/config"
	"yoru/internal/store"
)

func TestASavedShowFillsItsHoverCardWithoutAskingAniList(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	text, banner, tv, finished := "A quiet story.", "https://img/banner.jpg", "TV", "FINISHED"
	mal, score, minutes, episodes := 77, 84, 24, 12
	if _, err := h.store.ImportList(t.Context(), []store.Anime{{ID: 5, MalID: &mal, Romaji: "Show", Format: &tv, Status: &finished,
		Episodes: &episodes, Duration: &minutes, AverageScore: &score, Description: &text, Banner: &banner,
		Genres: `["Drama"]`, Studios: `["Madhouse"]`, StartDate: "2020-04-05", EndDate: "2020-06-21"}}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	code, body := h.call(t, "GET", "/api/anime/5/card", "")
	if code != http.StatusOK {
		t.Fatalf("%d %v", code, body)
	}
	for key, want := range map[string]any{"description": text, "banner": banner, "malId": 77.0, "score": 84.0, "duration": 24.0,
		"startDate": "2020-04-05", "endDate": "2020-06-21"} {
		if body[key] != want {
			t.Errorf("%s = %v, want %v", key, body[key], want)
		}
	}
	if g, _ := body["Genres"].([]any); len(g) != 1 || g[0] != "Drama" {
		t.Errorf("genres = %v", body["Genres"])
	}
	if s, _ := body["studios"].([]any); len(s) != 1 || s[0].(map[string]any)["name"] != "Madhouse" {
		t.Errorf("studios = %v", body["studios"])
	}
	if body["favourite"] != false {
		t.Errorf("favourite = %v, want false", body["favourite"])
	}
	on := true
	if err := h.store.PatchBookmark(t.Context(), 5, store.BookmarkPatch{Favourite: &on}); err != nil {
		t.Fatal(err)
	}
	if _, body := h.call(t, "GET", "/api/anime/5/card", ""); body["favourite"] != true {
		t.Errorf("favourite = %v, want true", body["favourite"])
	}
	if code, _ := h.call(t, "GET", "/api/anime/6/card", ""); code != http.StatusNotFound {
		t.Errorf("a show with nothing saved: %d, want 404", code)
	}
	if code, _ := h.call(t, "GET", "/api/anime/x/card", ""); code != http.StatusBadRequest {
		t.Errorf("no show at all: %d, want 400", code)
	}
}
