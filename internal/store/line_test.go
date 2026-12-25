package store

import (
	"context"
	"errors"
	"testing"
	"time"
)

func TestPostponeKeepsThePlaceAndTheTries(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	if _, err := s.Enqueue(ctx, 1, 1, []int{1, 2}); err != nil {
		t.Fatal(err)
	}
	if _, _, err := s.NextQueued(ctx); err != nil {
		t.Fatal(err)
	}
	if err := s.Postpone(ctx, 1, "1", errors.New("no site answers"), time.Now().Add(time.Hour)); err != nil {
		t.Fatal(err)
	}
	items, err := s.QueuedDownloads(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if len(items) != 2 || items[0].Episode != 1 || items[0].State != "pending" || items[0].Attempts != 0 || items[0].RetryAt == 0 ||
		items[0].Error == nil || *items[0].Error != "no site answers" {
		t.Errorf("line = %+v, want episode 1 first, waiting, with no try used", items)
	}
}

func TestQueuedCountsOnlyWhatIsNew(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	if err := s.RecordTorrent(ctx, TorrentRecord{InfoHash: "whole", Name: "whole", AnimeID: 1, EpKey: "1", FilePath: "1.mkv", TotalSize: 100}); err != nil {
		t.Fatal(err)
	}
	if err := s.SetCacheBytes(ctx, "whole", 0, 100, true); err != nil {
		t.Fatal(err)
	}
	if n, err := s.Enqueue(ctx, 1, 1, []int{1, 2, 3}); err != nil || n != 2 {
		t.Fatalf("queued %d, %v; want the two not downloaded yet", n, err)
	}
	if n, err := s.Enqueue(ctx, 1, 1, []int{2, 3, 4}); err != nil || n != 1 {
		t.Fatalf("queued %d, %v; want only the new one", n, err)
	}
	if _, err := s.w.ExecContext(ctx, `UPDATE download_queue SET state = 'failed' WHERE ep_key = '3'`); err != nil {
		t.Fatal(err)
	}
	if n, err := s.Enqueue(ctx, 1, 1, []int{2, 3}); err != nil || n != 1 {
		t.Fatalf("queued %d, %v; want the failed one counted", n, err)
	}
}

func TestTurningAlertsOffLeavesNoMuteOnAnUnlistedShow(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedAnime(t, s, 1)
	entry := func(id int, status string) {
		t.Helper()
		if _, err := s.ImportList(ctx, []Anime{{ID: id, Romaji: "Show", Synonyms: "[]", Genres: "[]"}},
			[]Entry{{ID: 100 + id, AnimeID: id, Status: &status}}, ImportMerge); err != nil {
			t.Fatal(err)
		}
	}
	entry(2, "PAUSED")
	for id := 1; id <= 2; id++ {
		if err := s.SetNotify(ctx, id, true); err != nil {
			t.Fatal(err)
		}
		if err := s.SetNotify(ctx, id, false); err != nil {
			t.Fatal(err)
		}
		if f, _ := s.FollowOf(ctx, id); f.On {
			t.Errorf("show %d still alerts after turning it off", id)
		}
	}
	entry(1, "CURRENT")
	entry(2, "CURRENT")
	if f, _ := s.FollowOf(ctx, 1); !f.On {
		t.Error("a show started later never alerts, because its bell was once turned off again")
	}
	if f, _ := s.FollowOf(ctx, 2); f.On {
		t.Error("a paused show muted by hand alerts once it is watched again")
	}
}

func TestADroppedShowWantsNothing(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	for id, status := range map[int]string{1: "DROPPED", 2: "COMPLETED"} {
		if _, err := s.ImportList(ctx, []Anime{{ID: id, Romaji: "Show", Synonyms: "[]", Genres: "[]"}},
			[]Entry{{ID: 100 + id, AnimeID: id, Status: &status}}, ImportMerge); err != nil {
			t.Fatal(err)
		}
		if err := s.SetAnimePref(ctx, id, "autodownload.want", "12"); err != nil {
			t.Fatal(err)
		}
	}
	if f, _ := s.FollowOf(ctx, 1); f.On || f.Wanted != 0 {
		t.Errorf("a dropped show says %+v, want nothing promised", f)
	}
	if f, _ := s.FollowOf(ctx, 2); !f.On || f.Wanted != 12 {
		t.Errorf("a finished show says %+v, want its episode still wanted", f)
	}
	follows := mustFollows(t, s)
	if hasFollow(follows, 1) || !hasFollow(follows, 2) {
		t.Errorf("follows = %+v, want the wanted episode looked for unless the show was dropped", follows)
	}
}

func TestAShowNotOutYetHasNotAired(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	for id, status := range map[int]string{1: "NOT_YET_RELEASED", 2: "FINISHED"} {
		if _, err := s.ImportList(ctx, []Anime{{ID: id, Romaji: "Show", Synonyms: "[]", Genres: "[]", Status: &status}}, nil, ImportMerge); err != nil {
			t.Fatal(err)
		}
	}
	if aired, _ := s.EpisodeAired(ctx, 1, 1); aired {
		t.Error("an unreleased show without a date counts as aired")
	}
	if aired, _ := s.EpisodeAired(ctx, 2, 1); !aired {
		t.Error("a finished show counts as not aired")
	}
}
