package torrent

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"sync/atomic"
	"testing"
	"time"
)

func progressing(t *testing.T, perSecond int64, total int64) *Client {
	t.Helper()
	start := time.Now()
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		got := min(total, int64(time.Since(start).Seconds()*float64(perSecond)))
		json.NewEncoder(w).Encode(map[string]any{
			"state": "live", "progress_bytes": got, "total_bytes": total, "finished": got >= total,
		})
	}))
	t.Cleanup(srv.Close)
	old := AwaitPoll
	AwaitPoll = 20 * time.Millisecond
	t.Cleanup(func() { AwaitPoll = old })
	return NewClient(srv.URL)
}

func TestACrawlingDownloadIsReportedSlow(t *testing.T) {
	c := progressing(t, 10<<10, 1<<30)
	err := c.AwaitPaced(context.Background(), 1, time.Minute, Pace{MinRate: 100 << 10, Window: 200 * time.Millisecond})
	var slow *SlowError
	if !errors.As(err, &slow) {
		t.Fatalf("got %v, want a slow download reported", err)
	}
	if slow.Rate > 50<<10 {
		t.Errorf("rate %.0f B/s, want about 10 KB/s", slow.Rate)
	}
}

func TestADownloadThatKeepsUpIsLeftToFinish(t *testing.T) {
	c := progressing(t, 50<<20, 10<<20)
	if err := c.AwaitPaced(context.Background(), 1, time.Minute, Pace{MinRate: 100 << 10, Window: 100 * time.Millisecond}); err != nil {
		t.Fatalf("a fast download was cut short: %v", err)
	}
}

func TestSleepDoesNotCountAgainstADownload(t *testing.T) {
	oldPoll, oldGap := AwaitPoll, sampleGap
	AwaitPoll, sampleGap = 20*time.Millisecond, 400*time.Millisecond
	t.Cleanup(func() { AwaitPoll, sampleGap = oldPoll, oldGap })
	polls := int64(0)
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		polls++
		if polls == 4 {
			time.Sleep(time.Second)
		}
		json.NewEncoder(w).Encode(map[string]any{
			"state": "live", "progress_bytes": polls * 1000, "total_bytes": 15000, "finished": polls >= 15,
		})
	}))
	defer srv.Close()
	err := NewClient(srv.URL).AwaitPaced(t.Context(), 1, time.Minute, Pace{MinRate: 12_000, Window: 300 * time.Millisecond})
	if err != nil {
		t.Fatalf("a download at a good speed was given up after a pause: %v", err)
	}
}

func TestLiveKeysAreLowerCase(t *testing.T) {
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		json.NewEncoder(w).Encode(map[string]any{"torrents": []map[string]any{
			{"id": 3, "info_hash": "ABCDEF"}, {"id": 4, "info_hash": ""}, {"id": 5, "info_hash": "012345"},
		}})
	}))
	defer srv.Close()
	live, err := NewClient(srv.URL).Live(t.Context())
	if err != nil {
		t.Fatal(err)
	}
	if len(live) != 2 || live["abcdef"] != 3 || live["012345"] != 5 {
		t.Fatalf("live = %v", live)
	}
}

func TestAwaitRidesOutFailingPolls(t *testing.T) {
	old := AwaitPoll
	AwaitPoll = 10 * time.Millisecond
	t.Cleanup(func() { AwaitPoll = old })
	polls, broken := 0, 3
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if polls++; polls <= broken {
			http.Error(w, "engine restarting", http.StatusServiceUnavailable)
			return
		}
		json.NewEncoder(w).Encode(map[string]any{"state": "live", "progress_bytes": 5, "total_bytes": 5, "finished": true})
	}))
	defer srv.Close()
	c := NewClient(srv.URL)
	if err := c.AwaitPaced(t.Context(), 1, time.Minute, Pace{}); err != nil {
		t.Fatalf("three failed polls ended the wait: %v", err)
	}
	polls, broken = 0, 1<<30
	var stall *StallError
	if err := c.AwaitPaced(t.Context(), 1, 60*time.Millisecond, Pace{}); !errors.As(err, &stall) || stall.Cause == "" {
		t.Fatalf("got %v, want a stall that says why", err)
	}
}

func TestNoPaceMeansNoSlowError(t *testing.T) {
	c := progressing(t, 10<<10, 4<<10)
	if err := c.AwaitPaced(context.Background(), 1, time.Minute, Pace{}); err != nil {
		t.Fatalf("got %v", err)
	}
}

func busyPack(t *testing.T, lead int) *Client {
	t.Helper()
	var asked atomic.Int64
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		n, mine := asked.Add(1), int64(0)
		if n > 40 {
			mine = 100
		}
		json.NewEncoder(w).Encode(map[string]any{
			"state": "live", "progress_bytes": 50 + mine, "total_bytes": 200, "finished": false,
			"file_progress": []int64{50, mine}, "file_included": []bool{true, true}, "lead": lead,
			"live": map[string]any{"snapshot": map[string]any{"useful_bytes": n << 20}},
		})
	}))
	t.Cleanup(srv.Close)
	old := AwaitPoll
	AwaitPoll = 10 * time.Millisecond
	t.Cleanup(func() { AwaitPoll = old })
	return NewClient(srv.URL)
}

func TestAFileWaitingOnItsBusyPackIsNotStalled(t *testing.T) {
	if err := busyPack(t, 0).AwaitPaced(t.Context(), 1, 100*time.Millisecond, Pace{File: 1, FileSize: 100}); err != nil {
		t.Fatalf("a file waiting while its pack downloads the one ahead was called stalled: %v", err)
	}
}

func TestTheLeadingFileStallsOnItsOwnBytes(t *testing.T) {
	var stall *StallError
	if err := busyPack(t, 1).AwaitPaced(t.Context(), 1, 100*time.Millisecond, Pace{File: 1, FileSize: 100}); !errors.As(err, &stall) {
		t.Fatalf("got %v; a file first in line that gets nothing must stall, whatever the rest of the pack gets", err)
	}
}

func TestAPackThatGetsNothingStalls(t *testing.T) {
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		json.NewEncoder(w).Encode(map[string]any{
			"state": "live", "progress_bytes": 50, "total_bytes": 200, "finished": false,
			"file_progress": []int64{50, 0}, "file_included": []bool{true, true},
			"live": map[string]any{"snapshot": map[string]any{"fetched_bytes": 1 << 20}},
		})
	}))
	t.Cleanup(srv.Close)
	old := AwaitPoll
	AwaitPoll = 10 * time.Millisecond
	t.Cleanup(func() { AwaitPoll = old })
	var stall *StallError
	if err := NewClient(srv.URL).AwaitPaced(t.Context(), 1, 80*time.Millisecond, Pace{File: 1, FileSize: 100}); !errors.As(err, &stall) {
		t.Fatalf("got %v, want a stall", err)
	}
}

func TestAnEpisodeIsDoneWhenItsOwnFileIs(t *testing.T) {
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		json.NewEncoder(w).Encode(map[string]any{
			"state": "live", "progress_bytes": 150, "total_bytes": 300, "finished": false,
			"file_progress": []int64{100, 50, 0}, "file_included": []bool{true, true, false},
		})
	}))
	t.Cleanup(srv.Close)
	old := AwaitPoll
	AwaitPoll = 10 * time.Millisecond
	t.Cleanup(func() { AwaitPoll = old })
	c := NewClient(srv.URL)

	if err := c.AwaitPaced(context.Background(), 1, time.Minute, Pace{File: 0, FileSize: 100}); err != nil {
		t.Fatalf("a whole file waited on the rest of its torrent: %v", err)
	}
	err := c.AwaitPaced(context.Background(), 1, 50*time.Millisecond, Pace{File: 1, FileSize: 100})
	var stall *StallError
	if !errors.As(err, &stall) || stall.Percent != 50 {
		t.Fatalf("got %v, want the half-done file to stall at 50%%", err)
	}
}
