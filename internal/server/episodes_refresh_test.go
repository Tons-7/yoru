package server

import (
	"context"
	"fmt"
	"net/http"
	"testing"
	"time"

	"yoru/internal/anilist"
	"yoru/internal/config"
)

func TestTheEpisodeListIsAskedAgainWithAnOldSavedShow(t *testing.T) {
	soon, later := time.Now().Add(3*24*time.Hour).Unix(), time.Now().Add(10*24*time.Hour).Unix()
	h := newHarness(t, config.Config{}, func(w http.ResponseWriter, _ *http.Request) {
		fmt.Fprintf(w, `{"data":{"Page":{"media":[{"id":6,"status":"RELEASING","title":{"romaji":"Show"},
			"nextAiringEpisode":{"episode":9,"airingAt":%d,"timeUntilAiring":1},"studios":{"nodes":[]}}]}}}`, later)
	})
	ctx := context.Background()
	status, title := "RELEASING", "Show"
	if _, err := h.server.importer.Save(ctx, []anilist.Media{{ID: 6, Status: &status, Title: anilist.Title{Romaji: &title},
		NextAiring: &anilist.Airing{Episode: 9, AiringAt: int(soon)}}}); err != nil {
		t.Fatal(err)
	}
	res, _ := h.do(t, "GET", "/api/episodes?id=6")
	if res.Header.Get(headerRefreshing) != "" {
		t.Error("a show saved just now is asked again")
	}
	if _, err := h.db.W.ExecContext(ctx, `UPDATE anime SET synced_at = synced_at - ? WHERE id = 6`, 7*24*3600); err != nil {
		t.Fatal(err)
	}
	res, body := h.do(t, "GET", "/api/episodes?id=6")
	if res.StatusCode != http.StatusOK || body["airingDue"] != false || res.Header.Get(headerRefreshing) == "" {
		t.Fatalf("with an old copy: %d due %v refreshing %q, want the page told to ask again",
			res.StatusCode, body["airingDue"], res.Header.Get(headerRefreshing))
	}
	deadline := time.Now().Add(5 * time.Second)
	for time.Now().Before(deadline) {
		if _, _, fresh, _ := h.server.importer.Kept(ctx, 6); fresh {
			break
		}
		time.Sleep(20 * time.Millisecond)
	}
	if res, _ = h.do(t, "GET", "/api/episodes?id=6"); res.Header.Get(headerRefreshing) != "" {
		t.Error("the page is still told to ask again after the refresh")
	}
}
