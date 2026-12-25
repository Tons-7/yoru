package server

import (
	"context"
	"fmt"
	"log/slog"
	"net/http"
	"strings"
	"sync"
	"testing"

	"yoru/internal/config"
	"yoru/internal/store"
)

func watchHarness(t *testing.T) *harness {
	t.Helper()
	h := newHarness(t, config.Config{}, nil)
	episodes := 12
	if _, err := h.store.ImportList(context.Background(),
		[]store.Anime{{ID: 1, Romaji: "Show", Synonyms: "[]", Genres: "[]", Episodes: &episodes}},
		nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	return h
}

func report(t *testing.T, h *harness, position, played float64) bool {
	t.Helper()
	code, body := h.call(t, "POST", "/api/progress",
		fmt.Sprintf(`{"animeId":1,"episode":1,"position":%v,"duration":1400,"played":%v}`, position, played))
	if code != http.StatusOK || body["saved"] != true {
		t.Fatalf("progress answered %d %v", code, body)
	}
	return body["watched"].(bool)
}

func progressOf(t *testing.T, h *harness) store.DirtyEntry {
	t.Helper()
	entry, err := h.store.ListEntry(context.Background(), 1)
	if err != nil {
		t.Fatal(err)
	}
	return entry
}

func TestProgressCountsAnEpisodeWatchedOnlyOncePlayed(t *testing.T) {
	h := watchHarness(t)

	if report(t, h, 100, 100) {
		t.Fatal("watched two minutes in")
	}
	if report(t, h, 1390, 5) {
		t.Fatal("a jump to the ending counted as watched")
	}
	watched := false
	for i := 0; i < 6 && !watched; i++ {
		watched = report(t, h, 1390, 120)
	}
	if !watched {
		t.Fatal("an episode played through to the end never counted as watched")
	}
	if !report(t, h, 60, 10) {
		t.Error("a watched episode lost its tick on a rewind")
	}
}

func TestProgressRefusesAReportWithoutAnEpisode(t *testing.T) {
	h := watchHarness(t)
	for _, body := range []string{`not json`, `{"animeId":1}`, `{"episode":1}`, `{"animeId":1,"episode":0}`} {
		if code, _ := h.call(t, "POST", "/api/progress", body); code != http.StatusBadRequest {
			t.Errorf("%s answered %d, want 400", body, code)
		}
	}
}

func TestMarkingWatchedByHandMovesListProgress(t *testing.T) {
	h := watchHarness(t)

	code, body := h.call(t, "POST", "/api/watched", `{"animeId":1,"episode":3}`)
	if code != http.StatusOK || body["watched"] != true {
		t.Fatalf("answered %d %v", code, body)
	}
	if got := progressOf(t, h).Progress; got != 3 {
		t.Errorf("progress is %d after marking episode 3", got)
	}

	if _, body := h.call(t, "POST", "/api/watched", `{"animeId":1,"episode":3,"watched":false}`); body["watched"] != false {
		t.Fatalf("unmarking answered %v", body)
	}
	if got := progressOf(t, h).Progress; got != 2 {
		t.Errorf("progress is %d after unmarking episode 3, want 2", got)
	}
	if code, _ := h.call(t, "POST", "/api/watched", `{"animeId":1}`); code != http.StatusBadRequest {
		t.Errorf("a mark without an episode answered %d, want 400", code)
	}
}

func TestScoreIsSavedAndBounded(t *testing.T) {
	h := watchHarness(t)

	if code, _ := h.call(t, "POST", "/api/score", `{"animeId":1,"score":80}`); code != http.StatusOK {
		t.Fatalf("answered %d", code)
	}
	if got := progressOf(t, h).Score; got != 80 {
		t.Errorf("score is %d, want 80", got)
	}
	for _, body := range []string{`{"animeId":1,"score":101}`, `{"animeId":1,"score":-1}`, `{"score":50}`} {
		if code, _ := h.call(t, "POST", "/api/score", body); code != http.StatusBadRequest {
			t.Errorf("%s answered %d, want 400", body, code)
		}
	}
	if got := progressOf(t, h).Score; got != 80 {
		t.Errorf("a refused score changed it to %d", got)
	}
}

func TestListStatusIsSavedAndUnknownOnesRefused(t *testing.T) {
	h := watchHarness(t)

	if code, body := h.call(t, "POST", "/api/status", `{"animeId":1,"status":"PAUSED","score":70}`); code != http.StatusOK {
		t.Fatalf("answered %d %v", code, body)
	}
	if e := progressOf(t, h); e.Status != "PAUSED" || e.Score != 70 {
		t.Errorf("entry is %s scored %d, want PAUSED 70", e.Status, e.Score)
	}

	h.call(t, "POST", "/api/status", `{"animeId":1,"status":"CURRENT"}`)
	if e := progressOf(t, h); e.Status != "CURRENT" || e.Score != 70 {
		t.Errorf("entry is %s scored %d, want CURRENT 70", e.Status, e.Score)
	}

	code, body := h.call(t, "POST", "/api/status", `{"animeId":1,"status":"WATCHING"}`)
	if code != http.StatusBadRequest || body["allowed"] == nil {
		t.Errorf("an unknown status answered %d %v", code, body)
	}
	if code, _ := h.call(t, "POST", "/api/status", `{"animeId":1,"status":"CURRENT","score":140}`); code != http.StatusBadRequest {
		t.Errorf("a score of 140 answered %d, want 400", code)
	}
}

func TestAStatusOnlyForNewShowsLeavesAListedShowAlone(t *testing.T) {
	h := watchHarness(t)
	set := func(body string) string {
		t.Helper()
		code, got := h.call(t, "POST", "/api/status", body)
		if code != http.StatusOK {
			t.Fatalf("%s answered %d %v", body, code, got)
		}
		status, _ := got["status"].(string)
		return status
	}

	if got := set(`{"animeId":1,"status":"PLANNING","onlyNew":true}`); got != "PLANNING" {
		t.Errorf("a show not on the list answered %q, want PLANNING", got)
	}
	if e := progressOf(t, h); e.Status != "PLANNING" {
		t.Fatalf("entry is %q, want the new show added as PLANNING", e.Status)
	}

	set(`{"animeId":1,"status":"COMPLETED","score":70}`)
	if got := set(`{"animeId":1,"status":"PLANNING","score":10,"onlyNew":true}`); got != "COMPLETED" {
		t.Errorf("a show already on the list answered %q, want the status it has, COMPLETED", got)
	}
	if e := progressOf(t, h); e.Status != "COMPLETED" || e.Score != 70 {
		t.Errorf("entry is %s scored %d, want COMPLETED 70 untouched", e.Status, e.Score)
	}

	if got := set(`{"animeId":1,"status":"PLANNING"}`); got != "PLANNING" {
		t.Errorf("without onlyNew it answered %q, want PLANNING", got)
	}
	if e := progressOf(t, h); e.Status != "PLANNING" {
		t.Errorf("entry is %s, want PLANNING", e.Status)
	}
}

func historyCount(t *testing.T, h *harness) int {
	t.Helper()
	code, body := h.call(t, "GET", "/api/history", "")
	if code != http.StatusOK {
		t.Fatalf("history answered %d %v", code, body)
	}
	return len(body["items"].([]any))
}

func TestHistoryListsWhatPlayedAndForgetsOnRequest(t *testing.T) {
	h := watchHarness(t)
	report(t, h, 100, 100)
	h.call(t, "POST", "/api/progress", `{"animeId":1,"episode":2,"position":50,"duration":1400,"played":50}`)
	if n := historyCount(t, h); n != 2 {
		t.Fatalf("history holds %d entries, want 2", n)
	}

	if code, _ := h.call(t, "POST", "/api/history/forget", `{}`); code != http.StatusBadRequest || historyCount(t, h) != 2 {
		t.Fatalf("an empty forget answered %d and left %d entries", code, historyCount(t, h))
	}

	if _, body := h.call(t, "POST", "/api/history/forget", `{"animeId":1,"episode":2}`); body["removed"] != float64(1) {
		t.Errorf("forgetting one episode removed %v", body["removed"])
	}
	if n := historyCount(t, h); n != 1 {
		t.Errorf("history holds %d entries after forgetting one", n)
	}
	h.call(t, "POST", "/api/history/forget", `{"all":true}`)
	if n := historyCount(t, h); n != 0 {
		t.Errorf("history holds %d entries after clearing it", n)
	}
}

func TestDismissingTakesAnEpisodeOutOfContinueWatching(t *testing.T) {
	h := watchHarness(t)
	ctx := context.Background()
	report(t, h, 300, 100)
	if at, err := h.store.ResumeAt(ctx, 1, "1"); err != nil || at != 300 {
		t.Fatalf("a half-watched episode resumes at %v, want 300 (err %v)", at, err)
	}

	if code, body := h.call(t, "POST", "/api/continue/dismiss", `{"animeId":1,"episode":1}`); code != http.StatusOK || body["dismissed"] != true {
		t.Fatalf("answered %d %v", code, body)
	}
	page, err := h.store.ContinueWatching(ctx, store.Paging{Page: 1, PerPage: 10})
	if err != nil {
		t.Fatal(err)
	}
	if len(page.Items) != 0 {
		t.Errorf("a dismissed episode is still offered to continue: %v", page.Items)
	}

	if code, body := h.call(t, "POST", "/api/continue/dismiss", `{"animeId":1,"episode":1,"undo":true}`); code != http.StatusOK || body["dismissed"] != false {
		t.Fatalf("Undo answered %d %v", code, body)
	}
	if page, err := h.store.ContinueWatching(ctx, store.Paging{Page: 1, PerPage: 10}); err != nil || len(page.Items) != 1 {
		t.Errorf("Undo left %v in Continue, want the episode back (%v)", page.Items, err)
	}
	if at, err := h.store.ResumeAt(ctx, 1, "1"); err != nil || at != 300 {
		t.Errorf("after Undo the episode resumes at %v, want 300 (%v)", at, err)
	}
	if code, _ := h.call(t, "POST", "/api/continue/dismiss", `{"animeId":1}`); code != http.StatusBadRequest {
		t.Errorf("a dismiss without an episode answered %d, want 400", code)
	}
}

func unread(t *testing.T, h *harness) (items int, count float64) {
	t.Helper()
	code, body := h.call(t, "GET", "/api/notifications", "")
	if code != http.StatusOK {
		t.Fatalf("notifications answered %d %v", code, body)
	}
	return len(body["items"].([]any)), body["unread"].(float64)
}

func TestNotificationsAreReadAndDeletedOneOrAll(t *testing.T) {
	h := watchHarness(t)
	ctx := context.Background()
	var ids []int64
	for episode := 1; episode <= 3; episode++ {
		anime := 1
		id, err := h.store.AddNotification(ctx, store.Notification{
			Kind: store.NotifyRelease, AnimeID: &anime, Episode: &episode, Title: fmt.Sprint("Episode ", episode),
		})
		if err != nil {
			t.Fatal(err)
		}
		ids = append(ids, id)
	}
	if items, count := unread(t, h); items != 3 || count != 3 {
		t.Fatalf("%d notifications, %v unread; want 3 and 3", items, count)
	}

	h.call(t, "POST", fmt.Sprint("/api/notifications/read?id=", ids[0]), "")
	if _, count := unread(t, h); count != 2 {
		t.Errorf("%v unread after reading one, want 2", count)
	}

	if code, _ := h.call(t, "DELETE", "/api/notifications?id=abc", ""); code != http.StatusBadRequest {
		t.Errorf("a malformed id answered %d, want 400", code)
	}
	if items, _ := unread(t, h); items != 3 {
		t.Fatalf("a malformed delete removed notifications: %d left", items)
	}

	if _, body := h.call(t, "DELETE", fmt.Sprint("/api/notifications?id=", ids[1]), ""); body["removed"] != float64(1) {
		t.Errorf("deleting one removed %v", body["removed"])
	}
	h.call(t, "POST", "/api/notifications/read", "")
	if items, count := unread(t, h); items != 2 || count != 0 {
		t.Errorf("%d notifications, %v unread after reading all; want 2 and 0", items, count)
	}
	h.call(t, "DELETE", "/api/notifications", "")
	if items, _ := unread(t, h); items != 0 {
		t.Errorf("%d notifications left after deleting all", items)
	}
}

func TestRemoveStatusTakesTheShowOffTheList(t *testing.T) {
	h := watchHarness(t)
	h.call(t, "POST", "/api/status", `{"animeId":1,"status":"CURRENT"}`)

	if code, body := h.call(t, "DELETE", "/api/status/1", ""); code != http.StatusOK {
		t.Fatalf("answered %d %v", code, body)
	}
	if e := progressOf(t, h); e.AnimeID != 0 {
		t.Errorf("the show is still listed as %s", e.Status)
	}
	if code, _ := h.call(t, "DELETE", "/api/status/abc", ""); code != http.StatusBadRequest {
		t.Errorf("a bad id answered %d, want 400", code)
	}
}

type lockedBuffer struct {
	mu  sync.Mutex
	buf strings.Builder
}

func (b *lockedBuffer) Write(p []byte) (int, error) {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.buf.Write(p)
}

func (b *lockedBuffer) String() string {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.buf.String()
}

func TestPlayerNoteIsLogged(t *testing.T) {
	var logged lockedBuffer
	h := newHarness(t, config.Config{}, nil, func(d *Deps) { d.Log = slog.New(slog.NewTextHandler(&logged, nil)) })

	code, _ := h.call(t, "POST", "/api/playback/note",
		`{"animeId":145064,"episode":6,"event":"ended","detail":{"next":7,"autoNext":true,"card":"up-next"}}`)
	if code != http.StatusNoContent {
		t.Fatalf("a note answered %d", code)
	}
	if want := "msg=player anime=145064 episode=6 event=ended autoNext=true card=up-next next=7"; !strings.Contains(logged.String(), want) {
		t.Errorf("log = %q, want a line with %q", logged.String(), want)
	}

	if code, _ := h.call(t, "POST", "/api/playback/note", `{"animeId":1,"episode":1,"event":"rm -rf"}`); code != http.StatusBadRequest {
		t.Errorf("an unknown event answered %d, want 400", code)
	}
	h.call(t, "POST", "/api/playback/note", `{"animeId":1,"episode":1,"event":"next","detail":{"by":"`+strings.Repeat("x", 500)+`"}}`)
	if strings.Contains(logged.String(), strings.Repeat("x", 81)) {
		t.Error("a long field was logged whole")
	}
}

func TestSkipsPreferTheViewersMark(t *testing.T) {
	h := watchHarness(t)
	opening := func() []map[string]any {
		t.Helper()
		code, body := h.call(t, "GET", "/api/episode/skips?anime=1&episode=1", "")
		if code != http.StatusOK {
			t.Fatalf("skips answered %d: %v", code, body)
		}
		var out []map[string]any
		ranges, _ := body["ranges"].([]any)
		for _, r := range ranges {
			if m := r.(map[string]any); m["kind"] == "op" {
				out = append(out, m)
			}
		}
		return out
	}
	if code, _ := h.call(t, "POST", "/api/episode/skips/mark", `{"animeId":1,"episode":1,"kind":"op","start":100,"end":103}`); code != http.StatusBadRequest {
		t.Errorf("a 3 s opening answered %d, want 400", code)
	}
	if code, body := h.call(t, "POST", "/api/episode/skips/mark", `{"animeId":1,"episode":1,"kind":"op","start":100,"end":190}`); code != http.StatusOK {
		t.Fatalf("mark answered %d: %v", code, body)
	}
	op := opening()
	if len(op) != 1 || op[0]["start"] != float64(100) || op[0]["end"] != float64(190) || op[0]["source"] != "marked" {
		t.Fatalf("opening = %v, want the viewer's 100-190 mark", op)
	}
	if code, _ := h.call(t, "POST", "/api/episode/skips/forget", `{"animeId":1,"episode":1}`); code != http.StatusOK {
		t.Fatal("forget refused")
	}
	if op := opening(); len(op) != 0 {
		t.Fatalf("after forgetting: %v, want no opening", op)
	}
}

func TestProgressLeavesTheSavedPlaceWhenNothingMoved(t *testing.T) {
	h := watchHarness(t)
	place := func() float64 {
		t.Helper()
		at, err := h.store.ResumeAt(context.Background(), 1, "1")
		if err != nil {
			t.Fatal(err)
		}
		return at
	}
	still := func(position float64) bool {
		t.Helper()
		code, body := h.call(t, "POST", "/api/progress",
			fmt.Sprintf(`{"animeId":1,"episode":1,"position":%v,"duration":1400,"played":0,"paused":true,"final":true,"still":true}`, position))
		if code != http.StatusOK || body["saved"] != true {
			t.Fatalf("progress answered %d %v", code, body)
		}
		return body["watched"].(bool)
	}

	report(t, h, 300, 100)
	report(t, h, 1080, 100)
	if still(300) {
		t.Error("a half watched episode came back as watched")
	}
	if at := place(); at != 1080 {
		t.Errorf("closing an old paused page moved the place to %v, want 1080", at)
	}
	for i := 0; i < 6; i++ {
		report(t, h, 1390, 120)
	}
	if !still(300) {
		t.Error("a watched episode came back as not watched")
	}
	if at := place(); at != 0 {
		t.Errorf("a finished episode resumes at %v after an old page closed", at)
	}
}
