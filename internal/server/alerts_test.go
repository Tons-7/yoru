package server

import (
	"context"
	"fmt"
	"net/http"
	"testing"

	"yoru/internal/store"
)

func TestAlertsListTheShowsThatAlert(t *testing.T) {
	h := watchHarness(t)
	ctx := context.Background()
	if err := h.store.SetNotify(ctx, 1, true); err != nil {
		t.Fatal(err)
	}
	code, body := h.call(t, "GET", "/api/alerts", "")
	if code != http.StatusOK {
		t.Fatalf("alerts answered %d %v", code, body)
	}
	shows := body["shows"].([]any)
	if len(shows) != 1 || body["enabled"] != true {
		t.Fatalf("alerts = %v", body)
	}
	show := shows[0].(map[string]any)
	if show["animeId"] != float64(1) || show["title"] != "Show" || show["because"] != "followed" {
		t.Errorf("show = %v", show)
	}

	if err := h.store.SetNotify(ctx, 1, false); err != nil {
		t.Fatal(err)
	}
	if _, body := h.call(t, "GET", "/api/alerts", ""); len(body["shows"].([]any)) != 0 {
		t.Errorf("a show turned off still alerts: %v", body)
	}
}

func TestNotificationsSayWhichShowsAreFilms(t *testing.T) {
	h := watchHarness(t)
	ctx := context.Background()
	film, one := "MOVIE", 1
	if _, err := h.store.ImportList(ctx,
		[]store.Anime{{ID: 2, Romaji: "Film", Synonyms: "[]", Genres: "[]", Format: &film, Episodes: &one}},
		nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	for _, id := range []int{1, 2} {
		if _, err := h.store.AddNotification(ctx, store.Notification{
			Kind: store.NotifyRelease, AnimeID: &id, Episode: &one, Title: "Episode 1 is available",
		}); err != nil {
			t.Fatal(err)
		}
	}
	_, body := h.call(t, "GET", "/api/notifications", "")
	for _, raw := range body["items"].([]any) {
		item := raw.(map[string]any)
		if got := item["film"] == true; got != (item["animeId"] == float64(2)) {
			t.Errorf("notification = %v", item)
		}
	}
}

func TestClearingLeavesAlertsThatCameLater(t *testing.T) {
	h := watchHarness(t)
	ids := []int64{}
	for range 3 {
		id, err := h.store.AddNotification(context.Background(), store.Notification{Kind: store.NotifyRelease, Title: "x"})
		if err != nil {
			t.Fatal(err)
		}
		ids = append(ids, id)
	}
	if _, body := h.call(t, "GET", "/api/notifications?limit=1", ""); body["last"] != float64(ids[2]) {
		t.Errorf("last = %v, want the newest of all, %d", body["last"], ids[2])
	}
	h.call(t, "POST", fmt.Sprint("/api/notifications/read?through=", ids[1]), "")
	if _, body := h.call(t, "GET", "/api/notifications", ""); body["unread"] != float64(1) {
		t.Errorf("unread = %v, want the later alert still unread", body["unread"])
	}
	if _, body := h.call(t, "DELETE", fmt.Sprint("/api/notifications?through=", ids[1]), ""); body["removed"] != float64(2) {
		t.Errorf("removed = %v, want 2", body["removed"])
	}
	if _, body := h.call(t, "GET", "/api/notifications", ""); len(body["items"].([]any)) != 1 {
		t.Errorf("items = %v, want the later alert kept", body["items"])
	}
	if code, _ := h.call(t, "DELETE", "/api/notifications?through=abc", ""); code != http.StatusBadRequest {
		t.Errorf("a bad id answered %d", code)
	}
}

func TestOneRequestReadsOrRemovesSeveralAlerts(t *testing.T) {
	h := watchHarness(t)
	ids := []int64{}
	for range 4 {
		id, err := h.store.AddNotification(context.Background(), store.Notification{Kind: store.NotifyRelease, Title: "x"})
		if err != nil {
			t.Fatal(err)
		}
		ids = append(ids, id)
	}
	h.call(t, "POST", fmt.Sprintf("/api/notifications/read?id=%d,%d", ids[0], ids[2]), "")
	if _, body := h.call(t, "GET", "/api/notifications", ""); body["unread"] != float64(2) {
		t.Errorf("unread = %v, want the two others", body["unread"])
	}
	for _, bad := range []string{"", ",", "abc", fmt.Sprintf("%d,", ids[1])} {
		if code, _ := h.call(t, "DELETE", "/api/notifications?id="+bad, ""); code != http.StatusBadRequest {
			t.Errorf("id=%q answered %d", bad, code)
		}
	}
	if _, body := h.call(t, "DELETE", fmt.Sprintf("/api/notifications?id=%d,%d", ids[1], ids[2]), ""); body["removed"] != float64(2) {
		t.Errorf("removed = %v, want 2", body["removed"])
	}
	if _, body := h.call(t, "GET", "/api/notifications", ""); len(body["items"].([]any)) != 2 {
		t.Errorf("items = %v, want the two not named kept", body["items"])
	}
}

func TestNotificationsNameTheirShow(t *testing.T) {
	h := watchHarness(t)
	anime, episode := 1, 3
	if _, err := h.store.AddNotification(context.Background(), store.Notification{
		Kind: store.NotifyRelease, AnimeID: &anime, Episode: &episode, Title: "Episode 3 is available",
	}); err != nil {
		t.Fatal(err)
	}
	_, body := h.call(t, "GET", "/api/notifications", "")
	item := body["items"].([]any)[0].(map[string]any)
	if item["show"] != "Show" || item["title"] != "Episode 3 is available" || item["episode"] != float64(3) {
		t.Errorf("notification = %v", item)
	}
}
