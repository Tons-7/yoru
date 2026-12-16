package server

import (
	"context"
	"io"
	"net/http"
	"testing"

	"yoru/internal/config"
	"yoru/internal/store"
)

func TestAnimePageNamesTheEpisodeCountStatusAndCoverAtTheTop(t *testing.T) {
	h := newHarness(t, config.Config{}, func(w http.ResponseWriter, _ *http.Request) {
		io.WriteString(w, `{"data":{"Page":{"media":[{"id":5205,"format":"MOVIE","status":"FINISHED","episodes":1,
			"title":{"romaji":"Kara no Kyoukai: Satsujin Kousatsu (Kou)"},
			"coverImage":{"extraLarge":"https://img.example/xl.jpg","large":"https://img.example/l.jpg"},
			"studios":{"nodes":[]}}]}}}`)
	})

	res, body := h.do(t, "GET", "/api/anime/5205")
	if res.StatusCode != http.StatusOK {
		t.Fatalf("status %d: %v", res.StatusCode, body)
	}
	if body["episodes"] != float64(1) || body["status"] != "FINISHED" || body["cover"] != "https://img.example/xl.jpg" {
		t.Errorf("the player reads these to know a film's end is its finale: episodes=%v status=%v cover=%v",
			body["episodes"], body["status"], body["cover"])
	}
}

func TestAnimePageFromTheSavedRecordStillNamesItsFacts(t *testing.T) {
	h := newHarness(t, config.Config{}, func(w http.ResponseWriter, _ *http.Request) {
		io.WriteString(w, `{"errors":[{"message":"Internal Server Error","status":500}]}`)
	})
	status, episodes := "FINISHED", 12
	if _, err := h.store.ImportList(context.Background(), []store.Anime{{
		ID: 154587, Romaji: "Sousou no Frieren", Status: &status, Episodes: &episodes,
	}}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}

	res, body := h.do(t, "GET", "/api/anime/154587")
	if res.StatusCode != http.StatusOK {
		t.Fatalf("status %d: %v", res.StatusCode, body)
	}
	if body["episodes"] != float64(12) || body["status"] != "FINISHED" {
		t.Errorf("saved record: episodes=%v status=%v", body["episodes"], body["status"])
	}
}
