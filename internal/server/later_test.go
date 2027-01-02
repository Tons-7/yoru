package server

import (
	"context"
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"strings"
	"testing"
	"time"

	"yoru/internal/library"
)

func TestEpisodesArePlannedMovedAndTakenBack(t *testing.T) {
	h, _ := downloadsHarness(t)
	body := func(at int64) string { return fmt.Sprintf(`{"animeId":1,"episodes":[7,6,6,0],"startAt":%d}`, at) }
	soon := time.Now().Add(time.Hour).Unix()
	if code, _ := h.call(t, "POST", "/api/download/later", body(soon)); code != http.StatusServiceUnavailable {
		t.Errorf("without an engine the plan answered %d", code)
	}
	h.server.prefetch = library.NewPrefetcher(h.store, nil, nil, slog.New(slog.NewTextHandler(io.Discard, nil)))

	for _, at := range []int64{0, time.Now().Add(farthestPlan + time.Hour).Unix()} {
		if code, _ := h.call(t, "POST", "/api/download/later", body(at)); code != http.StatusBadRequest {
			t.Errorf("a plan for %d answered %d", at, code)
		}
	}
	plans := func() []any {
		_, out := h.call(t, "GET", "/api/download/queue", "")
		return out["later"].([]any)
	}
	if code, out := h.call(t, "POST", "/api/download/later", body(soon)); code != http.StatusOK || out["planned"] != 2.0 {
		t.Fatalf("the plan answered %d: %v", code, out)
	}
	if code, _ := h.call(t, "POST", "/api/download/later", body(soon+3600)); code != http.StatusOK {
		t.Fatalf("moving the plan answered %d", code)
	}
	got := plans()
	if len(got) != 1 || got[0].(map[string]any)["startAt"] != float64(soon+3600) {
		t.Fatalf("plans = %v, want one at the new time", got)
	}
	if code, _ := h.call(t, "DELETE", "/api/download/later/1", ""); code != http.StatusBadRequest {
		t.Errorf("dropping nothing in particular answered %d", code)
	}
	if code, out := h.call(t, "DELETE", "/api/download/later/1?episode=6&episode=7", ""); code != http.StatusOK || out["dropped"] != 2.0 {
		t.Errorf("dropping answered %d: %v", code, out)
	}
	if got := plans(); len(got) != 0 {
		t.Errorf("plans = %v after dropping them", got)
	}
	hash := strings.Repeat("a1", 20)
	again := fmt.Sprintf(`{"animeId":1,"episodes":[6,7],"startAt":%d,"chosen":[{"episode":6,"infoHash":%q,"release":"A"},{"episode":7,"infoHash":"no"}]}`, soon, hash)
	if code, out := h.call(t, "POST", "/api/download/later", again); code != http.StatusOK || out["planned"] != 2.0 {
		t.Fatalf("planning again answered %d: %v", code, out)
	}
	if got := fmt.Sprint(plans()); !strings.Contains(got, hash) || strings.Contains(got, "infoHash:no") {
		t.Errorf("plans = %v, want the chosen release of episode 6 back", got)
	}
}

func TestTakingAShowOffTheListAgainKeepsWhatWasThereBefore(t *testing.T) {
	h, _ := downloadsHarness(t)
	ctx := context.Background()
	prepare := func(auto bool) {
		if code, body := h.call(t, "POST", "/api/status", `{"animeId":1,"status":"PLANNING"}`); code != http.StatusOK {
			t.Fatalf("status answered %d: %v", code, body)
		}
		if err := h.store.SetFollow(ctx, 1, false); err != nil {
			t.Fatal(err)
		}
		if !auto {
			return
		}
		if err := h.store.SetAnimePref(ctx, 1, "autodownload.enabled", "true"); err != nil {
			t.Fatal(err)
		}
	}
	for _, c := range []struct {
		undo           string
		auto, followed bool
	}{{"plain", false, false}, {"followed", false, true}, {"plain", true, true}, {"followed", true, true}} {
		prepare(c.auto)
		if code, body := h.call(t, "DELETE", "/api/status/1?undo="+c.undo, ""); code != http.StatusOK {
			t.Fatalf("undo answered %d: %v", code, body)
		}
		prefs, err := h.store.AnimePrefs(ctx, 1)
		if err != nil || (prefs["autodownload.enabled"] == "true") != c.auto {
			t.Errorf("undo %q left automatic downloads at %v, err %v; want %v", c.undo, prefs, err, c.auto)
		}
		state, err := h.store.FollowsOf(ctx, []int{1})
		if err != nil || state[1] != c.followed {
			t.Errorf("undo %q left the alert at %v, err %v; want %v", c.undo, state[1], err, c.followed)
		}
	}
}
