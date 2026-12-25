package server

import (
	"context"
	"testing"

	"yoru/internal/config"
)

func TestUndoOfMarkWatchedPutsTheShowBack(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	ctx := context.Background()
	seedShow(t, h, 1, 12)
	seedShow(t, h, 2, 12)
	if res, _ := h.postJSON(t, "/api/watched", map[string]any{"animeId": 1, "episode": 3}); res.StatusCode != 200 {
		t.Fatalf("mark: HTTP %d", res.StatusCode)
	}

	_, marked := h.postJSON(t, "/api/watched", map[string]any{"animeId": 1, "episode": 7, "undoable": true})
	undo, ok := marked["undo"].(map[string]any)
	if !ok || undo["progress"] != float64(3) {
		t.Fatalf("answer = %v, want the progress from before", marked)
	}
	if res, body := h.postJSON(t, "/api/watched", map[string]any{"animeId": 1, "episode": 7, "undo": undo}); res.StatusCode != 200 {
		t.Fatalf("undo: HTTP %d %v", res.StatusCode, body)
	}
	if e, _ := h.store.ListEntry(ctx, 1); e.Progress != 3 || e.Status != "CURRENT" {
		t.Errorf("entry = %+v, want watching at 3", e)
	}

	if err := h.store.SetFollow(ctx, 2, true); err != nil {
		t.Fatal(err)
	}
	automatic := map[string]string{"autodownload.enabled": "true", "autodownload.want": "4"}
	for key, value := range automatic {
		if err := h.store.SetAnimePref(ctx, 2, key, value); err != nil {
			t.Fatal(err)
		}
	}
	_, marked = h.postJSON(t, "/api/watched", map[string]any{"animeId": 2, "episode": 1, "undoable": true})
	if res, body := h.postJSON(t, "/api/watched", map[string]any{"animeId": 2, "episode": 1, "undo": marked["undo"]}); res.StatusCode != 200 {
		t.Fatalf("undo: HTTP %d %v", res.StatusCode, body)
	}
	if e, _ := h.store.ListEntry(ctx, 2); e.AnimeID != 0 {
		t.Errorf("a show that was on no list stayed on it: %+v", e)
	}
	if f, _ := h.store.FollowOf(ctx, 2); !f.On {
		t.Error("undo took away the alert that was already on")
	}
	prefs, err := h.store.AnimePrefs(ctx, 2)
	if err != nil {
		t.Fatal(err)
	}
	for key, value := range automatic {
		if prefs[key] != value {
			t.Errorf("%s = %q after undo, want %q as before", key, prefs[key], value)
		}
	}
}

func TestAStatusChangeAnswersWhetherTheShowStillAlerts(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	seedShow(t, h, 1, 12)
	alerts := func(status string) any {
		t.Helper()
		res, body := h.postJSON(t, "/api/status", map[string]any{"animeId": 1, "status": status})
		notify, ok := body["notify"].(map[string]any)
		if res.StatusCode != 200 || !ok {
			t.Fatalf("status: HTTP %d %v", res.StatusCode, body)
		}
		return notify["on"]
	}
	if alerts("CURRENT") != true {
		t.Error("a show set to Watching alerts, but the answer says it does not")
	}
	if alerts("DROPPED") != false {
		t.Error("a dropped show stops alerting, but the answer says it still does")
	}
}
