package server

import (
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"yoru/internal/library"
	"yoru/internal/torrent"
)

func TestAnIdleYoruLeavesTheTorrentsAlone(t *testing.T) {
	tick, idle := changesTick, changesIdle
	changesTick, changesIdle = 20*time.Millisecond, time.Hour
	t.Cleanup(func() { changesTick, changesIdle = tick, idle })

	paused := `{"state":"paused","total_bytes":400,"progress_bytes":40}`
	live := `{"state":"live","total_bytes":400,"progress_bytes":40,"live":{"download_speed":{"mbps":5}}}`
	var state atomic.Value
	var asked atomic.Int32
	state.Store(paused)
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch {
		case r.Method == http.MethodPost:
			state.Store(live)
			fmt.Fprint(w, "{}")
		case strings.HasSuffix(r.URL.Path, "/stats/v1"):
			asked.Add(1)
			fmt.Fprint(w, state.Load())
		default:
			fmt.Fprintf(w, `{"torrents":[{"id":1,"info_hash":%q}]}`, heldHash)
		}
	}))
	t.Cleanup(srv.Close)
	h := madeUpServer(t)
	tc := torrent.NewClient(srv.URL)
	h.server.cache = library.NewCache(h.store, tc, t.TempDir(), slog.New(slog.NewTextHandler(io.Discard, nil)))
	look := func() changeView {
		time.Sleep(changesTick)
		return h.server.changeNow(t.Context())
	}

	look()
	before := look()
	settled := asked.Load()
	for range 5 {
		if now := look(); markOf(now.marks) != markOf(before.marks) {
			t.Fatalf("marks went from %v to %v with nothing changed", before.marks, now.marks)
		}
	}
	if more := asked.Load() - settled; more != 0 {
		t.Errorf("asked a paused torrent %d more times", more)
	}

	if err := tc.Start(t.Context(), 1); err != nil {
		t.Fatal(err)
	}
	if now := look(); !now.moving || now.marks["downloads"] == before.marks["downloads"] {
		t.Errorf("a started download is not told: %+v", now)
	}
	look()
	running := asked.Load()
	look()
	look()
	if more := asked.Load() - running; more != 2 {
		t.Errorf("asked a running torrent %d times in 2 looks", more)
	}

	state.Store(paused)
	look()
	look()
	if err := h.store.SetScore(t.Context(), 101, 12); err != nil {
		t.Fatal(err)
	}
	if now := look(); now.marks["list"] == before.marks["list"] {
		t.Error("a saved score is not told")
	}
}
