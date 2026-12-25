package store

import (
	"context"
	"slices"
	"testing"
	"time"
)

func TestAReportFromAwayIsFiledUnderItsOwnDayOnce(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedCatalogue(t, s, 1, "FINISHED", 12)
	if _, err := s.SavePlayback(ctx, PlaybackState{AnimeID: 1, EpKey: "2", Position: 300, Duration: 1400, Played: 10}); err != nil {
		t.Fatal(err)
	}
	away := time.Now().Add(-48 * time.Hour)
	report := PlaybackState{AnimeID: 1, EpKey: "2", Position: 1390, Duration: 1400, Played: 1380,
		Catchup: true, At: away, Report: away.UnixMilli()}
	for range 2 {
		if watched, err := s.SavePlayback(ctx, report); err != nil || !watched {
			t.Fatalf("watched=%v err=%v", watched, err)
		}
	}
	var seconds float64
	s.r.QueryRow(`SELECT coalesce(sum(seconds), 0) FROM watch_time WHERE day = ?`, away.Format("2006-01-02")).Scan(&seconds)
	if seconds != 1380 {
		t.Errorf("%v seconds on the day it was watched, want 1380 once", seconds)
	}
	if at, _ := s.ResumeAt(ctx, 1, "2"); at != 300 {
		t.Errorf("resumes at %v, want the newer 300 kept", at)
	}
	if last, _ := s.PlayedAt(ctx, 1, "2"); time.Since(time.Unix(last, 0)) > time.Minute {
		t.Errorf("last played went back to %v", time.Unix(last, 0))
	}
}

func TestWatchingClearsTheReleaseAlert(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedCatalogue(t, s, 1, "RELEASING", 12)
	seedCatalogue(t, s, 2, "RELEASING", 12)
	alert := func(anime, episode int, kind string) {
		if _, err := s.AddNotification(ctx, Notification{Kind: kind, AnimeID: &anime, Episode: &episode, Title: "x"}); err != nil {
			t.Fatal(err)
		}
	}
	alert(1, 1, NotifyRelease)
	alert(1, 2, NotifyRelease)
	alert(1, 3, NotifyRelease)
	alert(1, 2, NotifySeason)
	alert(2, 1, NotifyRelease)
	unread := func(want int, when string) {
		t.Helper()
		if n, err := s.UnreadCount(ctx); err != nil || n != want {
			t.Errorf("%s: %d unread (%v), want %d", when, n, err, want)
		}
	}
	unread(5, "before")
	if _, err := s.MarkWatched(ctx, 1, 1); err != nil {
		t.Fatal(err)
	}
	unread(4, "after episode 1")
	if _, err := s.MarkWatched(ctx, 1, 2); err != nil {
		t.Fatal(err)
	}
	unread(3, "after episode 2")
}

func TestKeepSurvivesPlayingFromTheDownload(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	for _, hash := range []string{"kept", "plain"} {
		if err := s.TrackTorrent(ctx, hash, 1, "Pack"); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := s.w.Exec(`UPDATE cache_entry SET kept = 1 WHERE info_hash = 'kept'`); err != nil {
		t.Fatal(err)
	}
	for i, hash := range []string{"kept", "plain"} {
		if err := s.RecordTorrent(ctx, TorrentRecord{InfoHash: hash, EngineID: 1, Name: "Pack", AnimeID: i + 1, EpKey: "1", FileIndex: 0, FilePath: "1.mkv"}); err != nil {
			t.Fatal(err)
		}
		var kept int
		if err := s.r.QueryRow(`SELECT kept FROM cache_entry WHERE info_hash = ?`, hash).Scan(&kept); err != nil {
			t.Fatal(err)
		}
		if (kept == 1) != (hash == "kept") {
			t.Errorf("%s: kept=%d after playing from it", hash, kept)
		}
	}
}

func TestSeasonChecksWaitForTheirAnswer(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	if err := s.QueueSeasonCheck(ctx, []int{1, 2}); err != nil {
		t.Fatal(err)
	}
	if ids, _ := s.SeasonChecks(ctx); len(ids) != 0 {
		t.Fatalf("the first run queued %v, a new install must stay quiet", ids)
	}
	if err := s.MarkSource(ctx, "animeapi", 1); err != nil {
		t.Fatal(err)
	}
	for range 2 {
		if err := s.QueueSeasonCheck(ctx, []int{1, 2, 3}); err != nil {
			t.Fatal(err)
		}
	}
	if err := s.SeasonChecked(ctx, []int{3}); err != nil {
		t.Fatal(err)
	}
	if ids, _ := s.SeasonChecks(ctx); !slices.Equal(ids, []int{2, 1}) {
		t.Errorf("waiting = %v, want [2 1]", ids)
	}
}
