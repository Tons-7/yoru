package server

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"path/filepath"
	"strconv"
	"testing"
	"time"

	"yoru/internal/anilist"
	"yoru/internal/config"
	"yoru/internal/jobs"
	"yoru/internal/store"
)

func TestCountingIgnoresTheSortOrder(t *testing.T) {
	key := func(raw string) string {
		q, err := url.ParseQuery(raw)
		if err != nil {
			t.Fatal(err)
		}
		return countKey(q)
	}
	if key("genres=Drama&sort=score&page=2") != key("genres=Drama&sort=popular") {
		t.Error("another order counts the same results again")
	}
	if key("genres=Drama") == key("genres=Action") {
		t.Error("another filter needs its own count")
	}
	if key("q=piece") == key("q=piece&adult=true") {
		t.Error("a search with adult titles needs its own count")
	}
}

func TestTryNowForgetsRefreshesThatFailed(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	h.server.showRefresh.miss(1, true)
	h.server.showRefresh.miss(2, false)
	if code, body := h.call(t, "POST", "/api/anilist/recheck", ""); code != http.StatusOK || body["live"] != true {
		t.Fatalf("recheck answered %d %v", code, body)
	}
	if missed, _ := h.server.showRefresh.justMissed(1, time.Hour); missed {
		t.Error("the failed refresh still answers with the saved copy")
	}
	if missed, _ := h.server.showRefresh.justMissed(2, time.Hour); !missed {
		t.Error("a show without news is asked again")
	}
}

func TestTryNowNamesTheNetworkWhenItIsTheCause(t *testing.T) {
	portal := httptest.NewTLSServer(http.NotFoundHandler())
	t.Cleanup(portal.Close)
	_, foreign := http.Get(portal.URL)
	for want, err := range map[string]error{
		"certificate": foreign,
		"dns":         &net.DNSError{Err: "no such host", Name: "graphql.anilist.co"},
		"":            errors.New("HTTP 503"),
	} {
		if got := networkCause(fmt.Errorf("%w: %w", anilist.ErrUnreachable, err)); got != want {
			t.Errorf("%v is put down to %q, want %q", err, got, want)
		}
	}
}

func TestAutoDownloadLooksAtOnce(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	looked := make(chan struct{}, 4)
	s := jobs.New(quiet)
	s.Add(jobs.Job{Name: "release-watch", Every: time.Hour, Run: func(context.Context) error {
		looked <- struct{}{}
		return nil
	}})
	h.server.jobs = s
	for _, body := range []string{
		`{"key":"autodownload.enabled","value":"true"}`,
		`{"key":"autodownload.wait_hours","value":"0"}`,
	} {
		if code, out := h.call(t, "POST", "/api/prefs", body); code != http.StatusOK {
			t.Fatalf("%s answered %d %v", body, code, out)
		}
		select {
		case <-looked:
		case <-time.After(5 * time.Second):
			t.Fatalf("%s waits for the next timed check", body)
		}
		time.Sleep(50 * time.Millisecond)
	}
}

func TestAShowPausedElsewhereStopsAlerting(t *testing.T) {
	h, _ := downloadsHarness(t)
	ctx := t.Context()
	if code, body := h.call(t, "POST", "/api/status", `{"animeId":1,"status":"CURRENT"}`); code != http.StatusOK {
		t.Fatalf("status answered %d %v", code, body)
	}
	if f, err := h.store.FollowOf(ctx, 1); err != nil || !f.On {
		t.Fatalf("a show being watched does not alert: %+v, %v", f, err)
	}
	if _, err := h.db.W.ExecContext(ctx, `UPDATE list_entry SET status = 'PAUSED' WHERE anime_id = 1`); err != nil {
		t.Fatal(err)
	}
	if f, err := h.store.FollowOf(ctx, 1); err != nil || f.On {
		t.Errorf("paused on AniList, yet it still alerts: %+v, %v", f, err)
	}
}

func externalHarness(t *testing.T, addr string) (*harness, string) {
	t.Helper()
	h := newHarness(t, config.Config{Addr: addr}, nil)
	file := filepath.Join(t.TempDir(), "Show - 03.mkv")
	if err := os.WriteFile(file, []byte("x"), 0o644); err != nil {
		t.Fatal(err)
	}
	stamp, _ := h.store.NextScanStamp(t.Context())
	if _, err := h.store.SaveLocalFiles(t.Context(), stamp, []store.LocalFile{{Path: file, Size: 1, Modified: 1}}); err != nil {
		t.Fatal(err)
	}
	files, _ := h.store.LocalFiles(t.Context(), 0, true, store.Paging{Page: 1, PerPage: 10})
	if len(files.Items) != 1 {
		t.Fatalf("local files = %d", len(files.Items))
	}
	return h, "/api/local/" + strconv.Itoa(files.Items[0].ID) + "/stream"
}

func TestAnExternalLinkFromThisPCWorksOnOtherDevices(t *testing.T) {
	if len(lanAddrs()) == 0 {
		t.Skip("no network address here")
	}
	for addr, local := range map[string]bool{"0.0.0.0:4321": false, "127.0.0.1:4321": true} {
		h, source := externalHarness(t, addr)
		raw, _ := json.Marshal(map[string]any{"source": source})
		code, body := h.call(t, "POST", "/api/stream/external", string(raw))
		link, err := url.Parse(body["url"].(string))
		if code != http.StatusOK || err != nil {
			t.Fatalf("answered %d %v", code, body)
		}
		if loopbackHost(link.Host) != local {
			t.Errorf("listening on %s: link %s", addr, link.Host)
		}
	}
}
