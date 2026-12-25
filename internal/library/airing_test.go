package library

import (
	"context"
	"io"
	"log/slog"
	"testing"
	"time"

	"yoru/internal/indexer"
	"yoru/internal/score"
	"yoru/internal/store"
)

func airingStore(t *testing.T, nextEpisode int, airingAt int64, progress int) *store.Store {
	t.Helper()
	st := prefetchStore(t)
	ctx := context.Background()

	episodes := 13
	next := nextEpisode
	airing := int(airingAt)
	if _, err := st.ImportList(ctx, []store.Anime{{
		ID: 7, Romaji: "Bleach Sennen Kessen-hen Kashin Tan", Synonyms: "[]", Genres: "[]",
		Episodes: &episodes, NextEpisode: &next, NextAiringAt: &airing,
	}}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	if _, err := st.MarkWatched(ctx, 7, progress); err != nil {
		t.Fatal(err)
	}
	if err := st.SetFollow(ctx, 7, true); err != nil {
		t.Fatal(err)
	}
	if err := st.SetSetting(ctx, "notify.enabled", "true"); err != nil {
		t.Fatal(err)
	}
	return st
}

func pollWith(t *testing.T, st *store.Store, results []indexer.Torrent) WatchReport {
	t.Helper()
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	source := fixedIndexer{results: results}
	w := NewWatcher(st, NewFinder(st, source, log), log)

	rep, err := w.Poll(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	return rep
}

func TestNoNotificationBeforeTheEpisodeAirs(t *testing.T) {
	tomorrow := time.Now().Add(24 * time.Hour).Unix()
	st := airingStore(t, 6, tomorrow, 5)

	rep := pollWith(t, st, []indexer.Torrent{
		release("1111111111111111111111111111111111111111",
			"[Group] Bleach - Sennen Kessen-hen - Kashin Tan - 06 [1080p].mkv", 40),
	})

	if rep.Notified != 0 {
		t.Errorf("notified %d times about an episode that has not aired", rep.Notified)
	}
	items, _ := st.Notifications(context.Background(), false, 10)
	if len(items) != 0 {
		t.Errorf("notifications = %+v, want none", items)
	}
}

func TestNotifiesOnceTheEpisodeHasAired(t *testing.T) {
	anHourAgo := time.Now().Add(-time.Hour).Unix()
	st := airingStore(t, 6, anHourAgo, 5)

	rep := pollWith(t, st, []indexer.Torrent{
		release("1111111111111111111111111111111111111111",
			"[Group] Bleach - Sennen Kessen-hen - Kashin Tan - 06 [1080p].mkv", 40),
	})

	if rep.Notified != 1 {
		t.Fatalf("notified %d times, want one once it aired", rep.Notified)
	}
}

func TestAFilmAlertSaysFilm(t *testing.T) {
	ctx := context.Background()
	st := prefetchStore(t)
	film, one := "MOVIE", 1
	if _, err := st.ImportList(ctx, []store.Anime{
		{ID: 8, Romaji: "Film", Synonyms: "[]", Genres: "[]", Format: &film, Episodes: &one},
		{ID: 9, Romaji: "Series", Synonyms: "[]", Genres: "[]"},
	}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	log := slog.New(slog.DiscardHandler)
	w := NewWatcher(st, NewFinder(st, fixedIndexer{}, log), log)
	for id, want := range map[int]string{8: "The film is available", 9: "Episode 1 is available"} {
		var found score.Result
		found.Torrent = release(goodHash, "Release", 1)
		if err := w.notify(ctx, id, 1, &found, nil, false); err != nil {
			t.Fatal(err)
		}
		items, err := st.Notifications(ctx, false, 10)
		if err != nil {
			t.Fatal(err)
		}
		said := false
		for _, n := range items {
			said = said || *n.AnimeID == id && n.Title == want
		}
		if !said {
			t.Errorf("no alert for %d says %q: %+v", id, want, items)
		}
	}
}

func TestAutoDownloadWithNotificationsOff(t *testing.T) {
	anHourAgo := time.Now().Add(-time.Hour).Unix()
	st := airingStore(t, 6, anHourAgo, 5)
	ctx := context.Background()
	if err := st.SetSetting(ctx, "notify.enabled", "false"); err != nil {
		t.Fatal(err)
	}
	if err := st.SetSetting(ctx, "autodownload.enabled", "true"); err != nil {
		t.Fatal(err)
	}

	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	source := fixedIndexer{results: []indexer.Torrent{
		release("1111111111111111111111111111111111111111",
			"[Group] Bleach - Sennen Kessen-hen - Kashin Tan - 06 [1080p].mkv", 40),
	}}
	w := NewWatcher(st, NewFinder(st, source, log), log).
		WithDownloader(NewDownloader(st, NewPrefetcher(st, nil, nil, log), nil, log))
	rep, err := w.Poll(ctx)
	if err != nil {
		t.Fatal(err)
	}

	if rep.Notified != 0 {
		t.Errorf("notified %d times with notifications off", rep.Notified)
	}
	queued, _ := st.QueuedDownloads(ctx)
	if rep.Downloaded != 1 || len(queued) != 1 || queued[0].Episode != 6 {
		t.Fatalf("downloaded %d, queue %+v; want episode 6 queued", rep.Downloaded, queued)
	}
}

func TestCatchingUpAnnouncesOnlyTheLatestAiredEpisode(t *testing.T) {
	tomorrow := time.Now().Add(24 * time.Hour).Unix()
	st := airingStore(t, 6, tomorrow, 3)
	results := []indexer.Torrent{
		release("4444444444444444444444444444444444444444",
			"[Group] Bleach - Sennen Kessen-hen - Kashin Tan - 04 [1080p].mkv", 40),
		release("5555555555555555555555555555555555555555",
			"[Group] Bleach - Sennen Kessen-hen - Kashin Tan - 05 [1080p].mkv", 40),
	}

	if rep := pollWith(t, st, results); rep.Notified != 1 {
		t.Fatalf("notified %d, want episode 5 alone", rep.Notified)
	}
	if items, _ := st.Notifications(context.Background(), false, 10); len(items) != 1 || items[0].Episode == nil || *items[0].Episode != 5 {
		t.Fatalf("notifications = %+v, want episode 5", items)
	}
	if rep := pollWith(t, st, results); rep.Notified != 0 {
		t.Fatalf("second poll notified %d again", rep.Notified)
	}
}

func TestUnnumberedPackDoesNotAnnounceAnEpisode(t *testing.T) {
	st := airingStore(t, 6, time.Now().Add(-time.Hour).Unix(), 5)

	rep := pollWith(t, st, []indexer.Torrent{
		release("2222222222222222222222222222222222222222",
			"[Group] Bleach - Sennen Kessen-hen - Kashin Tan [1080p][BD]", 90),
	})

	if rep.Notified != 0 {
		t.Errorf("notified %d times from a pack with no stated range", rep.Notified)
	}
}

func TestStatedPackStillAnnounces(t *testing.T) {
	st := airingStore(t, 6, time.Now().Add(-time.Hour).Unix(), 5)

	rep := pollWith(t, st, []indexer.Torrent{
		release("3333333333333333333333333333333333333333",
			"[Group] Bleach - Sennen Kessen-hen - Kashin Tan (01-13) [1080p][Batch]", 90),
	})

	if rep.Notified != 1 {
		t.Errorf("notified %d times, want the stated range to count", rep.Notified)
	}
}
