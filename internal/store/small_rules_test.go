package store

import (
	"context"
	"errors"
	"slices"
	"testing"
	"time"
)

func TestATorrentIsNotCalledGoneWhenTheLookupFails(t *testing.T) {
	s := newTestStore(t)
	ctx, cancel := context.WithCancel(context.Background())
	if s.HasTorrent(ctx, "aaaa") {
		t.Error("a torrent nobody saved is known")
	}
	cancel()
	if !s.HasTorrent(ctx, "aaaa") {
		t.Error("a failed lookup says the torrent is gone, so its pictures are deleted")
	}
}

func TestOnlyPreferencesAreSentToDevices(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	for k, v := range map[string]string{"profile.avatar": "data:image/png;base64,AAAA", "library.paths": `["C:\\Anime"]`, "display.spoilers": "off"} {
		if err := s.SetSetting(ctx, k, v); err != nil {
			t.Fatal(err)
		}
	}
	p, err := s.Prefs(ctx, 0)
	if err != nil {
		t.Fatal(err)
	}
	all := p.All()
	if len(all) != len(Defaults) || all["profile.avatar"] != "" || all["library.paths"] != "" {
		t.Errorf("%d keys sent, want the %d preferences and nothing else", len(all), len(Defaults))
	}
	if all["display.spoilers"] != "off" {
		t.Error("a chosen preference is missing")
	}
}

func TestARevokedPhoneStopsGettingAlerts(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	if _, err := s.w.Exec(`INSERT INTO access_device (id, name, addr, status, requested_at) VALUES
		('ok', 'Phone', '', 'approved', 1), ('no', 'Phone', '', 'denied', 1)`); err != nil {
		t.Fatal(err)
	}
	for _, sub := range []PushSubscription{
		{Endpoint: "home", Device: "gone"}, {Endpoint: "paired", Device: "ok", Paired: true},
		{Endpoint: "denied", Device: "no", Paired: true}, {Endpoint: "gone", Device: "gone", Paired: true}, {Endpoint: "nameless", Paired: true},
	} {
		if err := s.SavePushSubscription(ctx, sub); err != nil {
			t.Fatal(err)
		}
	}
	if err := s.DeleteAnonymousPairedPush(ctx); err != nil {
		t.Fatal(err)
	}
	left, err := s.PushSubscriptions(ctx)
	if err != nil {
		t.Fatal(err)
	}
	var got []string
	for _, sub := range left {
		got = append(got, sub.Endpoint)
	}
	slices.Sort(got)
	if !slices.Equal(got, []string{"home", "paired"}) {
		t.Errorf("still alerted: %v", got)
	}
}

func TestASkipIsUnmarkedEvenWhenThePhoneHungUp(t *testing.T) {
	s := newTestStore(t)
	if _, err := s.w.Exec(`INSERT INTO skip_shared (key, sent_at) VALUES ('k', 1)`); err != nil {
		t.Fatal(err)
	}
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	s.UnmarkShared(ctx, "k")
	if n := count(t, s, `SELECT count(*) FROM skip_shared`); n != 0 {
		t.Error("the skip stays marked as shared, so it is never sent")
	}
}

func queueState(t *testing.T, s *Store, ep string) (state string, attempts int, at int64) {
	t.Helper()
	if err := s.r.QueryRow(`SELECT state, attempts, queued_at FROM download_queue WHERE ep_key = ?`, ep).Scan(&state, &attempts, &at); err != nil {
		t.Fatal(err)
	}
	return
}

func TestTheRunningDownloadStaysAheadOfAReorderedLine(t *testing.T) {
	s, ctx := rideAlongQueue(t)
	if _, err := s.Enqueue(ctx, 100, 1, []int{4}); err != nil {
		t.Fatal(err)
	}
	if ok, err := s.MoveQueued(ctx, 100, "4", "top"); err != nil || !ok {
		t.Fatalf("move: %v %v", ok, err)
	}
	_, _, running := queueState(t, s, "2")
	_, _, first := queueState(t, s, "4")
	_, _, second := queueState(t, s, "3")
	if running >= first || first >= second {
		t.Errorf("line is running %d, 4 at %d, 3 at %d; a paused download would lose its place", running, first, second)
	}
}

func TestAResumedDownloadGetsAllItsTriesAgain(t *testing.T) {
	for name, resume := range map[string]func(s *Store, ctx context.Context) error{
		"one episode": func(s *Store, ctx context.Context) error {
			_, err := s.SetQueuedPaused(ctx, 100, "2", false)
			return err
		},
		"download now": func(s *Store, ctx context.Context) error { _, err := s.PrioritiseWaiting(ctx, 100, "2"); return err },
		"a release": func(s *Store, ctx context.Context) error {
			if _, err := s.w.Exec(`UPDATE download_queue SET info_hash = 'other'`); err != nil {
				return err
			}
			_, err := s.SetReleaseQueuedPaused(ctx, "OTHER", -1, false)
			return err
		},
	} {
		s, ctx := rideAlongQueue(t)
		if err := s.Defer(ctx, 100, "2", errors.New("slow"), time.Now()); err != nil {
			t.Fatal(err)
		}
		if _, err := s.SetQueuedPaused(ctx, 100, "2", true); err != nil {
			t.Fatal(err)
		}
		if err := resume(s, ctx); err != nil {
			t.Fatal(err)
		}
		if state, attempts, _ := queueState(t, s, "2"); state != "pending" || attempts != 0 {
			t.Errorf("%s: %s with %d tries used, want a fresh start", name, state, attempts)
		}
	}
}

func TestAReplacedFileOfTheSamePackWaitsForTheNewOne(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedAnime(t, s, 1)
	for i, ep := range []string{"2", "3"} {
		if err := s.RecordTorrent(ctx, TorrentRecord{InfoHash: "pack", EngineID: 1, Name: "pack", AnimeID: 1, EpKey: ep,
			FileIndex: i, FilePath: ep + ".mkv", TotalSize: 100}); err != nil {
			t.Fatal(err)
		}
	}
	if err := s.SetCacheBytes(ctx, "pack", 0, 50, true); err != nil {
		t.Fatal(err)
	}
	if err := s.RecordTorrent(ctx, TorrentRecord{InfoHash: "pack", EngineID: 1, Name: "pack", AnimeID: 1, EpKey: "2",
		FileIndex: 5, FilePath: "2v2.mkv", TotalSize: 100}); err != nil {
		t.Fatal(err)
	}
	old := FileRef{InfoHash: "pack", FileIndex: 0}
	if files, err := s.SupersededFiles(ctx, 1, "2"); err != nil || !slices.Contains(files, old) {
		t.Fatalf("superseded files %+v, %v", files, err)
	}
	if ready, err := s.SupersededFileReady(ctx, 1, "2", old); err != nil || ready {
		t.Errorf("ready %v, %v before the new file is whole", ready, err)
	}
	if err := s.SetCacheBytes(ctx, "pack", 5, 50, true); err != nil {
		t.Fatal(err)
	}
	if ready, err := s.SupersededFileReady(ctx, 1, "2", old); err != nil || !ready {
		t.Errorf("ready %v, %v; the old file stays on the disk for good", ready, err)
	}
	if _, err := s.w.ExecContext(ctx, `UPDATE cache_entry SET kept = 1 WHERE info_hash = 'pack' AND file_index = 0`); err != nil {
		t.Fatal(err)
	}
	if ready, err := s.SupersededFileReady(ctx, 1, "2", old); err != nil || ready {
		t.Errorf("ready %v, %v; a kept file of the pack would be deleted", ready, err)
	}
}

func TestSearchForgivesALeftOutApostropheAndWordOrder(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	native := "進撃の 巨人"
	journey, toy, titan := anime(1, "Frieren: Beyond Journey's End"), anime(2, "Don't Toy with Me, Miss Nagatoro"), anime(3, "Shingeki no Kyojin")
	titan.Native = &native
	if _, err := s.ImportList(ctx, []Anime{journey, toy, titan, anime(4, "Cat Street"), anime(5, "Cats Eye")}, nil, ImportMerge); err != nil {
		t.Fatal(err)
	}
	for q, want := range map[string]int{
		"journeys end": 1, "beyond journeys": 1, "journey's end": 1, "dont toy": 2, "don't toy": 2, "Dont": 2,
		"frieren - beyond": 1, "巨人 進撃": 3, "進撃の 巨人": 3, "cats": 5,
	} {
		got, err := s.SearchLocal(ctx, q, 0)
		if err != nil {
			t.Fatalf("%q: %v", q, err)
		}
		if len(got) != 1 || got[0].ID != want {
			t.Errorf("%q finds %+v, want only show %d", q, got, want)
		}
		if _, err := s.Library(ctx, LibraryFilter{Query: q}, Paging{Page: 1, PerPage: 10}); err != nil {
			t.Errorf("library filter %q: %v", q, err)
		}
	}
	for _, q := range []string{"- -", "巨人 猫", "((", `"`, "dont OR"} {
		if got, err := s.SearchLocal(ctx, q, 0); err != nil || len(got) != 0 {
			t.Errorf("%q finds %+v, %v", q, got, err)
		}
	}
}
