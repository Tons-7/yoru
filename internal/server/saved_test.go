package server

import (
	"context"
	"io"
	"net/http"
	"testing"

	"yoru/internal/config"
	"yoru/internal/store"
)

func TestAnimePageFallsBackToSavedRecord(t *testing.T) {
	h := newHarness(t, config.Config{}, func(w http.ResponseWriter, _ *http.Request) {
		io.WriteString(w, `{"errors":[{"message":"Internal Server Error","status":500}]}`)
	})
	english, status := "Frieren", "FINISHED"
	if _, err := h.store.ImportList(context.Background(), []store.Anime{{
		ID: 154587, Romaji: "Sousou no Frieren", English: &english, Status: &status,
	}}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}

	res, body := h.do(t, "GET", "/api/anime/154587")
	if res.StatusCode != http.StatusOK {
		t.Fatalf("status %d: %v", res.StatusCode, body)
	}
	if res.Header.Get(headerSaved) == "" {
		t.Error("a saved record was not flagged as saved")
	}
	anime, _ := body["anime"].(map[string]any)
	if title, _ := anime["title"].(map[string]any); title["english"] != "Frieren" {
		t.Errorf("anime = %v", anime)
	}

	if res, _ := h.do(t, "GET", "/api/anime/999"); res.StatusCode != http.StatusBadGateway {
		t.Errorf("unsaved show during outage: status %d", res.StatusCode)
	}
}

func TestBrowseKeepsWhatItShows(t *testing.T) {
	h := newHarness(t, config.Config{}, func(w http.ResponseWriter, _ *http.Request) {
		io.WriteString(w, `{"data":{"Page":{"pageInfo":{"total":1,"hasNextPage":false},"media":[
			{"id":171018,"title":{"romaji":"Dandadan"},"status":"RELEASING","synonyms":[],"genres":["Action"],"studios":{"nodes":[{"id":6145,"name":"Science SARU"}]}}]}}}`)
	})

	res, body := h.do(t, "GET", "/api/browse?q=dandadan")
	if res.StatusCode != http.StatusOK {
		t.Fatalf("status %d: %v", res.StatusCode, body)
	}
	if res.Header.Get(headerLive) == "" || res.Header.Get(headerSaved) != "" {
		t.Errorf("live answer headers: %v", res.Header)
	}

	h.server.importer.Wait()
	if _, _, ok, _ := h.store.AnimeRecord(t.Context(), 171018); !ok {
		t.Error("browsed show never saved")
	}
	if missing, err := h.store.NotInCorpus(t.Context(), []int{171018}); err != nil || len(missing) != 0 {
		t.Errorf("the title list still lacks %v (%v)", missing, err)
	}
}
