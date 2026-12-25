package library

import (
	"context"
	"errors"
	"fmt"
	"slices"
	"testing"
	"time"

	"yoru/internal/indexer"
	"yoru/internal/store"
)

func watchedAnime(t *testing.T, st *store.Store, a store.Anime, progress int) {
	t.Helper()
	current := "CURRENT"
	a.ID, a.Romaji, a.Synonyms, a.Genres = 1, "Show", "[]", "[]"
	if _, err := st.ImportList(context.Background(), []store.Anime{a},
		[]store.Entry{{ID: 11, AnimeID: 1, Status: &current, Progress: progress}}, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
}

func dated(episodes, next int, at time.Time) store.Anime {
	when := int(at.Unix())
	return store.Anime{Episodes: &episodes, NextEpisode: &next, NextAiringAt: &when}
}

func autoWatcher(t *testing.T, st *store.Store, idx indexer.Source) *Watcher {
	t.Helper()
	if err := st.SetAnimePref(context.Background(), 1, "autodownload.enabled", "true"); err != nil {
		t.Fatal(err)
	}
	return NewWatcher(st, NewFinder(st, idx, discard()), discard()).WithDownloader(NewDownloader(st, nil, nil, discard()))
}

func episodesQueued(t *testing.T, st *store.Store) []int {
	t.Helper()
	var out []int
	for _, q := range queued(t, st) {
		out = append(out, q.Episode)
	}
	slices.Sort(out)
	return out
}

func releasesOf(from, to int) []indexer.Torrent {
	var out []indexer.Torrent
	for ep := from; ep <= to; ep++ {
		out = append(out, release(fmt.Sprintf("%040d", ep), fmt.Sprintf("[Best] Show - %02d [1080p].mkv", ep), 500))
	}
	return out
}

func TestTheLastEpisodeBeforeABreakIsFound(t *testing.T) {
	st := prefetchStore(t)
	ctx := context.Background()
	idx := &fixedIndexer{}
	w := NewWatcher(st, NewFinder(st, idx, discard()), discard())
	twelve := 12

	watchedAnime(t, st, dated(12, 5, time.Now().Add(-time.Minute)), 4)
	w.Poll(ctx)
	watchedAnime(t, st, store.Anime{Episodes: &twelve}, 4)
	idx.results = releasesOf(5, 5)
	if !w.Coverage(ctx)[1].Searches(5) {
		t.Error("the schedule doesn't count episode 5 as looked for")
	}
	rep, _ := w.Poll(ctx)
	if got := notifications(t, st); rep.Notified != 1 || len(got) != 1 || episodeOf(got[0]) != 5 {
		t.Fatalf("report %+v, notifications %+v; want episode 5 announced though no next date is known", rep, got)
	}
}

func TestADateDroppedBeforeItPassedIsForgotten(t *testing.T) {
	st := prefetchStore(t)
	ctx := context.Background()
	w := watcherWith(st, releasesOf(5, 5)...)
	twelve := 12
	watchedAnime(t, st, dated(12, 5, time.Now().Add(time.Hour)), 4)
	w.Poll(ctx)
	watchedAnime(t, st, store.Anime{Episodes: &twelve}, 4)
	w.Poll(ctx)
	if seen := w.airings(ctx); len(seen) != 0 {
		t.Errorf("remembered %+v, want a delayed episode forgotten", seen)
	}
	old := map[int]airDate{1: {Episode: 5, At: time.Now().Add(-20 * day).Unix()}}
	if latest, _ := latestOut(store.Follow{AnimeID: 1, Episodes: 12}, 0, old, time.Now().Unix()); latest != 0 {
		t.Errorf("episode %d still looked for weeks after it aired", latest)
	}
}

func TestAPremiereOfTwoEpisodesDownloadsBoth(t *testing.T) {
	st := prefetchStore(t)
	ctx := context.Background()
	watchedAnime(t, st, dated(12, 3, time.Now().Add(6*day)), 0)
	idx := &fixedIndexer{results: releasesOf(2, 2)}
	w := autoWatcher(t, st, idx)
	w.Poll(ctx)
	if got := episodesQueued(t, st); !slices.Equal(got, []int{2}) {
		t.Fatalf("queued %v, want episode 2, the only one out", got)
	}
	idx.results = releasesOf(1, 2)
	w.RulesChanged()
	w.finder = NewFinder(st, idx, discard())
	w.Poll(ctx)
	if got := episodesQueued(t, st); !slices.Equal(got, []int{1, 2}) {
		t.Errorf("queued %v, want both episodes of the premiere", got)
	}
}

func TestTheNewestEpisodeIsFoundHoweverFarBehind(t *testing.T) {
	st := prefetchStore(t)
	ctx := context.Background()
	watchedAnime(t, st, dated(0, 1101, time.Now().Add(6*day)), 10)
	if err := st.RecordNotified(ctx, "old:900", 1, 900); err != nil {
		t.Fatal(err)
	}
	w := autoWatcher(t, st, fixedIndexer{results: []indexer.Torrent{release(goodHash, "[Best] Show - 1100 [1080p].mkv", 500)}})
	if row := previewRow(t, w); row.Episode != 1100 {
		t.Errorf("preview %+v, want episode 1100", row)
	}
	w.Poll(ctx)
	if got := notifications(t, st); len(got) != 1 || episodeOf(got[0]) != 1100 {
		t.Errorf("notifications %+v, want episode 1100", got)
	}
	if got := episodesQueued(t, st); !slices.Equal(got, []int{1100}) {
		t.Errorf("queued %v, want the newest alone and no backlog", got)
	}
}

func TestTheFinaleIsFoundAfterWeeksOff(t *testing.T) {
	st := finishedShow(t, time.Now().AddDate(0, 0, -20), 10)
	ctx := context.Background()
	if err := st.RecordNotified(ctx, "old:10", 1, 10); err != nil {
		t.Fatal(err)
	}
	idx := flakySites(NewDownloader(st, NewPrefetcher(st, nil, nil, discard()), nil, discard()), st)
	idx.down.Store(false)
	w := NewWatcher(st, NewFinder(st, idx, discard()), discard())
	w.Poll(ctx)
	first := idx.searches.Load()
	w.finder = NewFinder(st, idx, discard())
	w.Poll(ctx)
	if first == 0 || idx.searches.Load() != first {
		t.Fatalf("searched %d times, then %d more; want one search every few hours", first, idx.searches.Load()-first)
	}
	w.RulesChanged()
	idx.results = releasesOf(12, 12)
	w.finder = NewFinder(st, idx, discard())
	w.Poll(ctx)
	if got := notifications(t, st); len(got) != 1 || episodeOf(got[0]) != 12 {
		t.Errorf("notifications %+v, want the finale", got)
	}
}

func TestAWantedFinaleIsFetchedLongAfterTheEnd(t *testing.T) {
	st := finishedShow(t, time.Now().AddDate(0, 0, -90), 11)
	ctx := context.Background()
	if err := st.SetAnimePref(ctx, 1, "autodownload.want", "12"); err != nil {
		t.Fatal(err)
	}
	w := watcherWith(st, releasesOf(12, 12)...).WithDownloader(NewDownloader(st, nil, nil, discard()))
	if !w.Coverage(ctx)[1].Searches(12) {
		t.Error("the schedule says episode 12 isn't looked for")
	}
	w.Poll(ctx)
	if got := episodesQueued(t, st); !slices.Equal(got, []int{12}) {
		t.Errorf("queued %v, want the wanted finale", got)
	}
}

func TestAFollowedFilmIsLookedForAfterItsPremiere(t *testing.T) {
	now := time.Now()
	film := store.Follow{AnimeID: 1, Episodes: 1, EndDate: now.AddDate(0, -5, 0).Format("2006-01-02")}
	film.FollowedAt = now.AddDate(0, -6, 0).Unix()
	if latest, slowly := latestOut(film, 0, nil, now.Unix()); latest != 1 || !slowly {
		t.Errorf("film followed before its premiere: %d, slowly %v; want it looked for now and then", latest, slowly)
	}
	film.FollowedAt = now.Unix()
	if latest, _ := latestOut(film, 0, nil, now.Unix()); latest != 0 {
		t.Error("an old film followed today would be announced as new")
	}
	film.FollowedAt = 0
	if latest, _ := latestOut(film, 0, nil, now.Unix()); latest != 0 {
		t.Error("a film nobody asked about is looked for")
	}

	st := prefetchStore(t)
	ctx := context.Background()
	seedList(t, st)
	if err := st.SetNotify(ctx, 1, true); err != nil {
		t.Fatal(err)
	}
	if follows, err := st.Follows(ctx); err != nil || len(follows) != 1 || time.Since(time.Unix(follows[0].FollowedAt, 0)) > time.Minute {
		t.Errorf("follows %+v, %v; want when it was followed", follows, err)
	}
}

func seedList(t *testing.T, st *store.Store) {
	t.Helper()
	one := 1
	if _, err := st.ImportList(context.Background(), []store.Anime{{ID: 1, Romaji: "Film", Synonyms: "[]", Genres: "[]", Episodes: &one}},
		nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
}

func TestALateDubIsAnnounced(t *testing.T) {
	st := prefetchStore(t)
	ctx := context.Background()
	if err := st.SetSetting(ctx, "notify.releases", "dub"); err != nil {
		t.Fatal(err)
	}
	watchedAnime(t, st, dated(12, 8, time.Now().Add(6*day)), 4)
	if err := st.RecordFetched(ctx, "5555555555555555555555555555555555555555", 1, 5); err != nil {
		t.Fatal(err)
	}
	dub := release(goodHash, "[Best] Show - 05 [1080p][Dual-Audio].mkv", 500)
	w := watcherWith(st, dub)
	w.Poll(ctx)
	if got := notifications(t, st); len(got) != 1 || episodeOf(got[0]) != 5 {
		t.Fatalf("notifications %+v, want the dub of episode 5", got)
	}
	if queued := episodesQueued(t, st); len(queued) != 0 {
		t.Errorf("queued %v for a dub alert", queued)
	}
	w.RulesChanged()
	w.Poll(ctx)
	if got := notifications(t, st); len(got) != 1 {
		t.Errorf("%d alerts for one dub", len(got))
	}
}

func TestAFixIsTakenThoughAnotherGroupRanksFirst(t *testing.T) {
	st := prefetchStore(t)
	setAiring(t, st, 5, time.Now().Add(time.Hour))
	ctx := context.Background()
	const v1, v2, v3 = "1111111111111111111111111111111111111111", "2222222222222222222222222222222222222222", "4444444444444444444444444444444444444444"
	st.RecordNotified(ctx, v1, 1, 4)
	st.RecordTorrent(ctx, store.TorrentRecord{InfoHash: v1, Name: "[Best] Show - 04 [1080p].mkv", AnimeID: 1, EpKey: "4", TotalSize: 1 << 30})
	w := autoWatcher(t, st, fixedIndexer{results: []indexer.Torrent{
		release("3333333333333333333333333333333333333333", "[Other] Show - 04 [1080p].mkv", 900),
		release(v1, "[Best] Show - 04 [1080p].mkv", 500),
		release(v2, "[Best] Show - 04v2 [1080p].mkv", 30),
		release(v3, "[Best] Show - 04v3 [1080p].mkv", 20),
	}})
	w.Poll(ctx)
	if items := queued(t, st); len(items) != 1 || items[0].InfoHash != v3 {
		t.Fatalf("queued %+v, want the newest fix of the release taken", items)
	}
}

func TestAFailedLookForAFixIsRepeatedSoon(t *testing.T) {
	st := prefetchStore(t)
	setAiring(t, st, 5, time.Now().Add(time.Hour))
	ctx := context.Background()
	st.RecordNotified(ctx, goodHash, 1, 4)
	st.RecordTorrent(ctx, store.TorrentRecord{InfoHash: goodHash, Name: "[Best] Show - 04 [1080p].mkv", AnimeID: 1, EpKey: "4", TotalSize: 1 << 30})
	w := autoWatcher(t, st, brokenIndexer{})
	w.Poll(ctx)
	if !w.lookDue(1, 4) {
		t.Error("a search no site answered put the next look off for hours")
	}
}

func TestAFailedAutoDownloadIsQueuedAgain(t *testing.T) {
	st := prefetchStore(t)
	setAiring(t, st, 5, time.Now().Add(time.Hour))
	ctx := context.Background()
	w := autoWatcher(t, st, fixedIndexer{results: releasesOf(4, 4)})
	w.Poll(ctx)
	failQueued(t, st)
	w.Poll(ctx)
	if items := queued(t, st); len(items) != 1 || items[0].State != "pending" {
		t.Fatalf("queued %+v, want the failed episode back in line", items)
	}
	failQueued(t, st)
	w.Poll(ctx)
	if items := queued(t, st); items[0].State != "failed" {
		t.Error("it was queued again at once, want hours between tries")
	}

	w.lookedAt = nil
	if err := st.EnqueueRelease(ctx, 1, 0, 4, otherHash, "picked"); err != nil {
		t.Fatal(err)
	}
	q, _, err := st.NextQueued(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if err := st.FinishQueued(ctx, 1, "4", q.InfoHash, errors.New("gone")); err != nil {
		t.Fatal(err)
	}
	w.Poll(ctx)
	if items := queued(t, st); items[0].State != "failed" {
		t.Error("a release picked by hand was tried again by itself")
	}
}

func TestALoadedStartDoesNotEndAWaitOrAWish(t *testing.T) {
	st := prefetchStore(t)
	setAiring(t, st, 5, time.Now().Add(time.Hour))
	ctx := context.Background()
	if err := st.RecordTorrent(ctx, store.TorrentRecord{InfoHash: goodHash, Name: "[Best] Show - 04 [1080p].mkv", AnimeID: 1, EpKey: "4", TotalSize: 1 << 30}); err != nil {
		t.Fatal(err)
	}
	if err := st.MarkReadied(ctx, goodHash, time.Now().Unix()); err != nil {
		t.Fatal(err)
	}
	if st.HeldEpisode(ctx, 1, 4) {
		t.Error("an episode with only its start loaded counts as held")
	}
	if err := st.SetAnimePref(ctx, 1, "autodownload.want", "4"); err != nil {
		t.Fatal(err)
	}
	w := watcherWith(st, releasesOf(4, 4)...).WithDownloader(NewDownloader(st, nil, nil, discard()))
	w.Poll(ctx)
	if got := episodesQueued(t, st); !slices.Equal(got, []int{4}) {
		t.Errorf("queued %v, want the wanted episode", got)
	}
	if err := st.PinPlaying(ctx, 1, "4", goodHash, 0); err != nil {
		t.Fatal(err)
	}
	if !st.HeldEpisode(ctx, 1, 4) {
		t.Error("an episode that is being watched doesn't count as held")
	}
}
