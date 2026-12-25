package server

import (
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"sync/atomic"
	"testing"
	"time"

	"yoru/internal/config"
	"yoru/internal/library"
	"yoru/internal/metadata"
	"yoru/internal/player"
	"yoru/internal/store"
)

func skipHarness(t *testing.T, aniskip http.HandlerFunc) *harness {
	t.Helper()
	site := httptest.NewServer(aniskip)
	t.Cleanup(site.Close)
	meta := metadata.New()
	meta.SetURL("aniskip", site.URL)
	h := newHarness(t, config.Config{}, nil, func(d *Deps) {
		d.Enricher = library.NewEnricher(d.Store, meta, slog.New(slog.DiscardHandler))
	})
	mal := 100
	if _, err := h.store.ImportList(t.Context(), []store.Anime{{ID: 1, Romaji: "Show", MalID: &mal}}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	if err := h.store.SetSetting(t.Context(), "skips.share", "false"); err != nil {
		t.Fatal(err)
	}
	return h
}

func skipsOf(t *testing.T, h *harness, duration int) (map[string]string, bool) {
	t.Helper()
	code, out := h.call(t, "GET", fmt.Sprintf("/api/episode/skips?anime=1&episode=1&duration=%d", duration), "")
	if code != http.StatusOK {
		t.Fatalf("skips: %d %v", code, out)
	}
	got := map[string]string{}
	for _, r := range out["ranges"].([]any) {
		r := r.(map[string]any)
		got[r["kind"].(string)] = fmt.Sprint(r["source"], " ", r["start"])
	}
	return got, out["finding"].(bool)
}

func saveOwn(t *testing.T, h *harness, kind, source string, start, length float64) {
	t.Helper()
	r := player.SkipRange{Kind: kind, Start: start, End: start + 90, Source: source, Length: length}
	if err := h.store.SaveOwnSkip(t.Context(), 1, 1, r); err != nil {
		t.Fatal(err)
	}
}

const twoSkips = `{"found":true,"results":[
	{"interval":{"startTime":1300,"endTime":1390},"skipType":"ed","skipId":"ending"},
	{"interval":{"startTime":5,"endTime":60},"skipType":"recap","skipId":"recap"}]}`

func TestASlowAniSkipDoesNotHoldBackOwnMarks(t *testing.T) {
	old := library.SkipsWait
	library.SkipsWait = 50 * time.Millisecond
	t.Cleanup(func() { library.SkipsWait = old })
	answer := make(chan struct{})
	h := skipHarness(t, func(w http.ResponseWriter, r *http.Request) {
		<-answer
		io.WriteString(w, twoSkips)
	})
	saveOwn(t, h, "op", "marked", 100, 1440)
	asked := time.Now()
	got, finding := skipsOf(t, h, 1440)
	if waited := time.Since(asked); waited > 5*time.Second {
		t.Errorf("the mark waited %s for AniSkip", waited)
	}
	if got["op"] != "marked 100" || len(got) != 1 || !finding {
		t.Errorf("while AniSkip is quiet: %v, finding %v; want the mark alone and another look", got, finding)
	}
	close(answer)
	for end := time.Now().Add(10 * time.Second); ; time.Sleep(20 * time.Millisecond) {
		got, finding = skipsOf(t, h, 1440)
		if got["ed"] == "aniskip 1300" && !finding {
			return
		}
		if time.Now().After(end) {
			t.Fatalf("after the answer: %v, finding %v", got, finding)
		}
	}
}

func TestTimesFromAnotherLengthOfTheEpisodeComeLast(t *testing.T) {
	h := skipHarness(t, func(w http.ResponseWriter, r *http.Request) { io.WriteString(w, `{"found":false}`) })
	saveOwn(t, h, "op", "found", 100, 1440)
	saveOwn(t, h, "ed", "found", 1300, 0)
	if got, _ := skipsOf(t, h, 1441); got["op"] != "found 100" || got["ed"] != "found 1300" {
		t.Errorf("the same length: %v", got)
	}
	if got, _ := skipsOf(t, h, 1470); got["op"] != "" || got["ed"] != "found 1300" {
		t.Errorf("a longer file: %v, want no opening from the other one", got)
	}
	saveOwn(t, h, "op", "marked", 110, 1440)
	if got, _ := skipsOf(t, h, 1470); got["op"] != "marked 110" {
		t.Errorf("nothing better than the mark: %v", got)
	}
	saveOwn(t, h, "op", "found", 130, 1470)
	if got, _ := skipsOf(t, h, 1470); got["op"] != "found 130" {
		t.Errorf("found in this very file: %v", got)
	}
	if got, _ := skipsOf(t, h, 1440); got["op"] != "marked 110" {
		t.Errorf("the file it was marked in: %v", got)
	}

	if err := h.store.SetSetting(t.Context(), "sync.progress_at", store.EndingThreshold); err != nil {
		t.Fatal(err)
	}
	saveOwn(t, h, "ed", "found", 1300, 1440)
	if at := h.server.endingFor(t.Context(), 1, 1, 1470); at != 0 {
		t.Errorf("the ending of another length counts: %v", at)
	}
}

func TestAWrongSkipStaysAwayWithoutSharing(t *testing.T) {
	var votes atomic.Int32
	h := skipHarness(t, func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodGet {
			votes.Add(1)
		}
		io.WriteString(w, twoSkips)
	})
	saveOwn(t, h, "op", "found", 100, 1440)
	if got, _ := skipsOf(t, h, 1440); got["ed"] != "aniskip 1300" || got["op"] != "found 100" {
		t.Fatalf("before: %v", got)
	}
	for _, body := range []string{`{"id":"ending","up":false}`, `{"animeId":1,"episode":1,"kind":"op","up":false}`} {
		if code, answer := h.call(t, "POST", "/api/episode/skips/vote", body); code != http.StatusNoContent {
			t.Fatalf("vote: %d %v", code, answer)
		}
	}
	if got, _ := skipsOf(t, h, 1440); got["ed"] != "" || got["op"] != "" || got["recap"] == "" {
		t.Errorf("after: %v, want only the recap", got)
	}
	if !h.store.FoundRejected(t.Context(), 1, 1, "op") || h.store.FoundRejected(t.Context(), 1, 2, "op") {
		t.Error("the finder may bring back what was called wrong, or skips another episode")
	}
	if votes.Load() != 0 {
		t.Error("a vote was sent with sharing off")
	}
}

func TestARecapIsKnownBesideOwnSongs(t *testing.T) {
	var asked atomic.Int32
	h := skipHarness(t, func(w http.ResponseWriter, r *http.Request) {
		asked.Add(1)
		io.WriteString(w, twoSkips)
	})
	saveOwn(t, h, "op", "marked", 100, 1440)
	saveOwn(t, h, "ed", "marked", 1310, 1440)
	h.store.SetSetting(t.Context(), "playback.autoskip_recap", "false")
	if got, _ := skipsOf(t, h, 1440); asked.Load() != 0 || len(got) != 2 {
		t.Errorf("asked %d times for %v with every part known", asked.Load(), got)
	}
	h.store.SetSetting(t.Context(), "playback.autoskip_recap", "true")
	if got, _ := skipsOf(t, h, 1440); got["recap"] != "aniskip 5" || got["ed"] != "marked 1310" {
		t.Errorf("recaps skipped: %v", got)
	}
	h.store.SetSetting(t.Context(), "playback.autoskip_recap", "false")
	if got, _ := skipsOf(t, h, 1440); got["recap"] != "aniskip 5" {
		t.Errorf("the saved recap was left out: %v", got)
	}
}

func TestForgettingAMarkForgetsItsSound(t *testing.T) {
	h := watchHarness(t)
	ctx := t.Context()
	saveOwn(t, h, "op", "marked", 100, 1440)
	for _, part := range []string{"op", "ed"} {
		if err := h.store.SaveSkipPrint(ctx, 1, part, []uint32{1, 2, 3}); err != nil {
			t.Fatal(err)
		}
	}
	if code, out := h.call(t, "POST", "/api/episode/skips/forget", `{"animeId":1,"episode":1}`); code != http.StatusOK {
		t.Fatalf("forget: %d %v", code, out)
	}
	if _, ok := h.store.SkipPrint(ctx, 1, "op"); ok {
		t.Error("the sound of the forgotten mark is still matched")
	}
	if _, ok := h.store.SkipPrint(ctx, 1, "ed"); !ok {
		t.Error("the ending's sound went too")
	}
}
