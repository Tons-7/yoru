package store

import (
	"context"
	"slices"
	"testing"
	"time"
)

func TestANewOrderOfTheLineIsTold(t *testing.T) {
	s := newTestStore(t)
	ctx := t.Context()
	seedCatalogue(t, s, 100, "FINISHED", 12)
	if _, err := s.Enqueue(ctx, 100, 0, []int{1, 2, 3}); err != nil {
		t.Fatal(err)
	}
	before := s.DownloadsStamp(ctx)
	if moved, err := s.MoveQueued(ctx, 100, "3", "top"); err != nil || !moved {
		t.Fatalf("moved %v, %v", moved, err)
	}
	if s.DownloadsStamp(ctx) == before {
		t.Error("another device's Downloads page keeps the old order")
	}
}

func TestPlannedDownloadsStartAtTheirTime(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedCatalogue(t, s, 100, "FINISHED", 12)
	now := time.Now()
	soon, far := now.Add(time.Hour), now.Add(28*24*time.Hour)

	before := s.DownloadsStamp(ctx)
	if n, err := s.PlanDownloads(ctx, 100, 0, []int{3, 1, 2, 0}, soon); err != nil || n != 3 {
		t.Fatalf("planned %d, err %v; want 3", n, err)
	}
	if s.DownloadsStamp(ctx) == before {
		t.Error("an open Downloads page isn't told about a new plan")
	}
	if _, err := s.PlanDownloads(ctx, 100, 0, []int{2, 7}, far); err != nil {
		t.Fatal(err)
	}
	plans, err := s.LaterDownloads(ctx)
	if err != nil || len(plans) != 2 {
		t.Fatalf("plans = %+v, err %v; want two", plans, err)
	}
	if !slices.Equal(plans[0].Episodes, []int{1, 3}) || plans[0].StartAt != soon.Unix() || plans[0].Title != "Show" {
		t.Errorf("first plan = %+v, want episodes 1 and 3", plans[0])
	}
	if !slices.Equal(plans[1].Episodes, []int{2, 7}) || plans[1].StartAt != far.Unix() {
		t.Errorf("second plan = %+v, want episodes 2 and 7", plans[1])
	}

	if got, err := s.StartLater(ctx, now); err != nil || len(got) != 0 {
		t.Fatalf("%v started before their time, err %v", got, err)
	}
	if got, err := s.StartLater(ctx, soon.Add(48*time.Hour)); err != nil || !slices.Equal(got, []EpisodeRef{{100, "1"}, {100, "3"}}) {
		t.Fatalf("%v started, err %v; want 1 and 3, also when Yoru opens days late", got, err)
	}
	queued, err := s.QueuedDownloads(ctx)
	if err != nil || len(queued) != 2 || queued[0].Episode != 1 || queued[1].Episode != 3 {
		t.Fatalf("queue = %+v, err %v; want episodes 1 and 3", queued, err)
	}
	if plans, _ = s.LaterDownloads(ctx); len(plans) != 1 {
		t.Errorf("a started plan stays: %+v", plans)
	}
}

func TestAPlanEndsWhenItsEpisodeIsDownloadedNowOrTakenBack(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedCatalogue(t, s, 100, "FINISHED", 12)
	at := time.Now().Add(time.Hour)
	if _, err := s.PlanDownloads(ctx, 100, 0, []int{1, 2, 3, 4}, at); err != nil {
		t.Fatal(err)
	}
	if _, err := s.Enqueue(ctx, 100, 0, []int{1}); err != nil {
		t.Fatal(err)
	}
	if err := s.EnqueueRelease(ctx, 100, 0, 2, "aaaa", "A"); err != nil {
		t.Fatal(err)
	}
	if n, err := s.DropLater(ctx, 100, []int{3, 9}); err != nil || n != 1 {
		t.Fatalf("dropped %d, err %v; want 1", n, err)
	}
	plans, err := s.LaterDownloads(ctx)
	if err != nil || len(plans) != 1 || !slices.Equal(plans[0].Episodes, []int{4}) {
		t.Errorf("plans = %+v, err %v; want only episode 4", plans, err)
	}
}

func TestAPlanHoldsBackWhatWaitsInTheLine(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedCatalogue(t, s, 100, "FINISHED", 12)
	if _, err := s.Enqueue(ctx, 100, 0, []int{1, 2, 3}); err != nil {
		t.Fatal(err)
	}
	if q, ok, err := s.NextQueued(ctx); err != nil || !ok || q.Episode != 1 {
		t.Fatalf("running %+v, %v, %v", q, ok, err)
	}
	if n, err := s.PlanDownloads(ctx, 100, 0, []int{1, 2, 4}, time.Now().Add(time.Hour)); err != nil || n != 2 {
		t.Errorf("planned %d, err %v; want 2 and 4", n, err)
	}
	plans, _ := s.LaterDownloads(ctx)
	if len(plans) != 1 || !slices.Equal(plans[0].Episodes, []int{2, 4}) {
		t.Errorf("plans = %+v, want episodes 2 and 4", plans)
	}
	queued, _ := s.QueuedDownloads(ctx)
	if len(queued) != 2 || queued[0].Episode != 1 || queued[1].Episode != 3 {
		t.Errorf("the line = %+v, want the running episode and the one not planned", queued)
	}
}

func TestAPlanKeepsTheReleaseThatWasChosen(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedCatalogue(t, s, 100, "FINISHED", 12)
	if err := s.EnqueueRelease(ctx, 100, 0, 2, "aaaa", "A"); err != nil {
		t.Fatal(err)
	}
	at := time.Now().Add(time.Hour)
	for _, when := range []time.Time{at.Add(time.Hour), at} {
		if _, err := s.PlanDownloads(ctx, 100, 0, []int{1, 2}, when); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := s.StartLater(ctx, at); err != nil {
		t.Fatal(err)
	}
	queued, err := s.QueuedDownloads(ctx)
	if err != nil || len(queued) != 2 || queued[0].InfoHash != "" || queued[1].InfoHash != "aaaa" || queued[1].Release != "A" {
		t.Errorf("queue = %+v, err %v; want episode 2 from release A", queued, err)
	}
}

func TestStartingAPlanNowAndTakingItBackKeepTheChosenRelease(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedCatalogue(t, s, 100, "FINISHED", 12)
	if err := s.EnqueueRelease(ctx, 100, 0, 2, "aaaa", "A"); err != nil {
		t.Fatal(err)
	}
	at := time.Now().Add(time.Hour)
	if _, err := s.PlanDownloads(ctx, 100, 0, []int{1, 2}, at); err != nil {
		t.Fatal(err)
	}
	plans := func() []LaterDownload {
		t.Helper()
		plans, err := s.LaterDownloads(ctx)
		if err != nil || len(plans) != 1 || !slices.Equal(plans[0].Episodes, []int{1, 2}) {
			t.Fatalf("plans = %+v, err %v; want episodes 1 and 2", plans, err)
		}
		if got := plans[0].Chosen; len(got) != 1 || got[0].Episode != 2 || got[0].InfoHash != "aaaa" || got[0].Release != "A" {
			t.Errorf("chosen = %+v, want release A for episode 2", got)
		}
		return plans
	}
	queued := func() {
		t.Helper()
		got, err := s.QueuedDownloads(ctx)
		if err != nil || len(got) != 2 || got[0].InfoHash != "" || got[1].InfoHash != "aaaa" || got[1].Release != "A" {
			t.Errorf("queue = %+v, err %v; want episode 2 from release A", got, err)
		}
	}
	chosen := plans()[0].Chosen
	if _, err := s.DropLater(ctx, 100, []int{1, 2}); err != nil {
		t.Fatal(err)
	}
	if _, err := s.PlanDownloads(ctx, 100, 0, []int{1, 2}, at, chosen...); err != nil {
		t.Fatal(err)
	}
	plans()
	if _, err := s.Enqueue(ctx, 100, 0, []int{1, 2}); err != nil {
		t.Fatal(err)
	}
	queued()
	if _, err := s.Enqueue(ctx, 100, 0, []int{1, 2}); err != nil {
		t.Fatal(err)
	}
	queued()
}

func TestPlansOfSeenEpisodesEndAndComeBackWithUndo(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedCatalogue(t, s, 100, "FINISHED", 12)
	if _, err := s.MarkWatched(ctx, 100, 2); err != nil {
		t.Fatal(err)
	}
	at := time.Now().Add(time.Hour)
	if _, err := s.PlanDownloads(ctx, 100, 0, []int{1, 3, 4, 5, 6, 12}, at); err != nil {
		t.Fatal(err)
	}
	planned := func() (out []int) {
		plans, err := s.LaterDownloads(ctx)
		if err != nil {
			t.Fatal(err)
		}
		for _, one := range plans {
			out = append(out, one.Episodes...)
		}
		return out
	}
	before, err := s.BeforeMark(ctx, 100, 5)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := s.MarkWatched(ctx, 100, 5); err != nil {
		t.Fatal(err)
	}
	if got := planned(); !slices.Equal(got, []int{1, 6, 12}) {
		t.Errorf("after watching 5: %v, want 1 to see again, 6 and 12", got)
	}
	if err := s.UndoMark(ctx, 100, 5, before); err != nil {
		t.Fatal(err)
	}
	if got := planned(); !slices.Equal(got, []int{1, 3, 4, 5, 6, 12}) {
		t.Errorf("after undo: %v, want every plan back", got)
	}
	if err := s.SetListStatus(ctx, 100, "COMPLETED", -1); err != nil {
		t.Fatal(err)
	}
	if got := planned(); !slices.Equal(got, []int{1}) {
		t.Errorf("after completing the show: %v, want only the one to see again", got)
	}
}

func TestAWatchedEpisodeIsNoLongerPlanned(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedCatalogue(t, s, 100, "FINISHED", 12)
	if _, err := s.PlanDownloads(ctx, 100, 0, []int{1, 2}, time.Now().Add(time.Hour)); err != nil {
		t.Fatal(err)
	}
	if _, err := s.MarkWatched(ctx, 100, 1); err != nil {
		t.Fatal(err)
	}
	if s.StartsLater(ctx, 100, 1) || !s.StartsLater(ctx, 100, 2) {
		t.Error("want only episode 2 to start later")
	}
}

func TestOnlyEpisodesThatWereNotInTheLineCountAsAdded(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedCatalogue(t, s, 100, "FINISHED", 12)
	if _, err := s.Enqueue(ctx, 100, 0, []int{1, 2}); err != nil {
		t.Fatal(err)
	}
	added, err := s.EnqueueNew(ctx, 100, 0, []int{1, 2, 3, 4})
	if err != nil || !slices.Equal(added, []int{3, 4}) {
		t.Errorf("added = %v, err %v; want 3 and 4", added, err)
	}
}
