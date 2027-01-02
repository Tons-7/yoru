package library

import (
	"context"
	"fmt"
	"slices"
	"strings"
	"testing"
	"time"

	"yoru/internal/indexer"
	"yoru/internal/store"
)

func watchedShow(t *testing.T, airs time.Time) *store.Store {
	t.Helper()
	st := prefetchStore(t)
	setAiring(t, st, 5, airs)
	return st
}

func setAiring(t *testing.T, st *store.Store, nextEpisode int, airs time.Time) {
	t.Helper()
	ctx := context.Background()
	episodes, current, planning := 12, "CURRENT", "PLANNING"
	at := int(airs.Unix())
	if _, err := st.ImportList(ctx,
		[]store.Anime{
			{ID: 1, Romaji: "Show", Synonyms: "[]", Genres: "[]", Episodes: &episodes, NextEpisode: &nextEpisode, NextAiringAt: &at},
			{ID: 2, Romaji: "Later", Synonyms: "[]", Genres: "[]", Episodes: &episodes},
		},
		[]store.Entry{{ID: 11, AnimeID: 1, Status: &current, Progress: 3}, {ID: 12, AnimeID: 2, Status: &planning}},
		store.ImportMerge); err != nil {
		t.Fatal(err)
	}
}

func notifications(t *testing.T, st *store.Store) []store.Notification {
	t.Helper()
	items, err := st.Notifications(context.Background(), false, 50)
	if err != nil {
		t.Fatal(err)
	}
	return items
}

func watcherWith(st *store.Store, releases ...indexer.Torrent) *Watcher {
	idx := fixedIndexer{results: releases}
	return NewWatcher(st, NewFinder(st, idx, discard()), discard())
}

func episodeOf(n store.Notification) int {
	if n.Episode == nil {
		return 0
	}
	return *n.Episode
}

func TestWatcherAnnouncesAnEpisodeOnceItAirs(t *testing.T) {
	st := prefetchStore(t)
	setAiring(t, st, 4, time.Now().Add(time.Hour))
	ctx := context.Background()
	w := watcherWith(st,
		release(goodHash, "[Best] Show - 04 [1080p].mkv", 500),
		release(deadHash, "[Best] Show - 05 [1080p].mkv", 500),
		release("3333333333333333333333333333333333333333", "[Best] Later - 01 [1080p].mkv", 500),
	)

	rep, err := w.Poll(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if rep.Checked != 1 || rep.Notified != 0 || len(notifications(t, st)) != 0 {
		t.Fatalf("announced before anything aired: %+v", rep)
	}

	setAiring(t, st, 5, time.Now().Add(time.Hour))
	rep, _ = w.Poll(ctx)
	got := notifications(t, st)
	if rep.Notified != 1 || len(got) != 1 || episodeOf(got[0]) != 4 {
		t.Fatalf("report = %+v, notifications = %+v; want episode 4 announced", rep, got)
	}
	if rep, _ := w.Poll(ctx); rep.Notified != 0 || len(notifications(t, st)) != 1 {
		t.Fatalf("a later poll announced it again: %+v", rep)
	}
}

func TestWatcherAnnouncesOnlyTheLatestWhateverWasRecordedBefore(t *testing.T) {
	st := prefetchStore(t)
	setAiring(t, st, 10, time.Now().Add(24*time.Hour))
	ctx := context.Background()
	for ep := 4; ep <= 6; ep++ {
		if err := st.RecordNotified(ctx, fmt.Sprintf("old:%d", ep), 1, ep); err != nil {
			t.Fatal(err)
		}
	}
	var releases []indexer.Torrent
	for ep := 4; ep <= 9; ep++ {
		releases = append(releases, release(fmt.Sprintf("%040d", ep), fmt.Sprintf("[Best] Show - %02d [1080p].mkv", ep), 500))
	}
	w := watcherWith(st, releases...)

	rep, _ := w.Poll(ctx)
	got := notifications(t, st)
	if rep.Notified != 1 || len(got) != 1 || episodeOf(got[0]) != 9 {
		t.Fatalf("report = %+v, notifications = %+v; want episode 9 alone", rep, got)
	}
	if rep, _ := w.Poll(ctx); rep.Notified != 0 || len(notifications(t, st)) != 1 {
		t.Fatalf("a later poll announced more: %+v", rep)
	}
}

func TestAutoDownloadLeavesAPlannedEpisodeToItsTime(t *testing.T) {
	st := watchedShow(t, time.Now().Add(time.Hour))
	ctx := context.Background()
	if err := st.SetAnimePref(ctx, 1, "autodownload.enabled", "true"); err != nil {
		t.Fatal(err)
	}
	tonight := time.Now().Add(time.Hour)
	if _, err := st.PlanDownloads(ctx, 1, 0, []int{4}, tonight); err != nil {
		t.Fatal(err)
	}
	w := watcherWith(st, release(goodHash, "[Best] Show - 04 [1080p].mkv", 500)).
		WithDownloader(NewDownloader(st, nil, nil, discard()))
	for range 2 {
		if _, err := w.Poll(ctx); err != nil {
			t.Fatal(err)
		}
	}
	if queued, _ := st.QueuedDownloads(ctx); len(queued) != 0 || !st.StartsLater(ctx, 1, 4) {
		t.Errorf("queued = %+v, want the episode left for its time", queued)
	}
	if got, err := st.StartLater(ctx, tonight); err != nil || len(got) != 1 {
		t.Errorf("started %v, %v at its time", got, err)
	}
}

func TestAutoDownloadCatchesUpWhatAiredWhileOff(t *testing.T) {
	st := prefetchStore(t)
	setAiring(t, st, 6, time.Now().Add(time.Hour))
	ctx := context.Background()
	if err := st.SetAnimePref(ctx, 1, "autodownload.enabled", "true"); err != nil {
		t.Fatal(err)
	}
	if err := st.RecordNotified(ctx, "old:3", 1, 3); err != nil {
		t.Fatal(err)
	}
	w := watcherWith(st,
		release(goodHash, "[Best] Show - 04 [1080p].mkv", 500),
		release(deadHash, "[Best] Show - 05 [1080p].mkv", 500),
	).WithDownloader(NewDownloader(st, nil, nil, discard()))

	for range 2 {
		if _, err := w.Poll(ctx); err != nil {
			t.Fatal(err)
		}
	}
	queued, err := st.QueuedDownloads(ctx)
	if err != nil {
		t.Fatal(err)
	}
	var episodes []int
	for _, q := range queued {
		episodes = append(episodes, q.Episode)
	}
	if fmt.Sprint(episodes) != "[4 5]" {
		t.Errorf("queued %v, want [4 5]", episodes)
	}
	if got := notifications(t, st); len(got) != 1 || episodeOf(got[0]) != 5 {
		t.Errorf("notifications = %+v, want episode 5 alone", got)
	}
}

func TestCatchUpIsSpreadOverPolls(t *testing.T) {
	st := prefetchStore(t)
	setAiring(t, st, 12, time.Now().Add(time.Hour))
	ctx := context.Background()
	if err := st.SetAnimePref(ctx, 1, "autodownload.enabled", "true"); err != nil {
		t.Fatal(err)
	}
	if err := st.RecordNotified(ctx, "old:3", 1, 3); err != nil {
		t.Fatal(err)
	}
	var releases []indexer.Torrent
	for ep := 4; ep <= 11; ep++ {
		if ep == 6 {
			continue
		}
		releases = append(releases, release(fmt.Sprintf("%040d", ep), fmt.Sprintf("[Best] Show - %02d [1080p].mkv", ep), 500))
	}
	w := watcherWith(st, releases...).WithDownloader(NewDownloader(st, nil, nil, discard()))

	count := func() int {
		queued, err := st.QueuedDownloads(ctx)
		if err != nil {
			t.Fatal(err)
		}
		return len(queued)
	}
	w.Poll(ctx)
	if n := count(); n != 4 {
		t.Fatalf("first poll queued %d, want 4, 5, 7 and 11", n)
	}
	w.Poll(ctx)
	w.Poll(ctx)
	if n := count(); n != 7 {
		t.Errorf("after three polls %d queued, want 7", n)
	}
}

func TestAFixedReleaseReplacesTheTakenOne(t *testing.T) {
	st := prefetchStore(t)
	setAiring(t, st, 5, time.Now().Add(time.Hour))
	ctx := context.Background()
	if err := st.SetAnimePref(ctx, 1, "autodownload.enabled", "true"); err != nil {
		t.Fatal(err)
	}
	const v1, v2 = "1111111111111111111111111111111111111111", "2222222222222222222222222222222222222222"
	if err := st.RecordNotified(ctx, v1, 1, 4); err != nil {
		t.Fatal(err)
	}
	if err := st.RecordTorrent(ctx, store.TorrentRecord{InfoHash: v1, Name: "[Best] Show - 04 [1080p].mkv",
		AnimeID: 1, EpKey: "4", TotalSize: 1 << 30}); err != nil {
		t.Fatal(err)
	}
	w := watcherWith(st,
		release(v1, "[Best] Show - 04 [1080p].mkv", 500),
		release(v2, "[Best] Show - 04v2 [1080p].mkv", 20),
	).WithDownloader(NewDownloader(st, nil, nil, discard()))

	if _, err := st.PlanDownloads(ctx, 1, 0, []int{4}, time.Now().Add(time.Hour)); err != nil {
		t.Fatal(err)
	}
	w.Poll(ctx)
	if early, _ := st.QueuedDownloads(ctx); len(early) != 0 || !st.StartsLater(ctx, 1, 4) {
		t.Fatalf("queued %+v, want the planned episode left for its time", early)
	}
	if _, err := st.DropLater(ctx, 1, []int{4}); err != nil {
		t.Fatal(err)
	}
	for range 2 {
		w.Poll(ctx)
	}
	queued, err := st.QueuedDownloads(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if len(queued) != 1 || queued[0].Episode != 4 || queued[0].InfoHash != v2 {
		t.Fatalf("queued %+v, want episode 4 pinned to the v2", queued)
	}
}

func TestNothingReplacesATakenEpisodeButAFix(t *testing.T) {
	st := prefetchStore(t)
	setAiring(t, st, 5, time.Now().Add(time.Hour))
	ctx := context.Background()
	st.SetAnimePref(ctx, 1, "autodownload.enabled", "true")
	const taken = "1111111111111111111111111111111111111111"
	st.RecordNotified(ctx, taken, 1, 4)
	st.RecordTorrent(ctx, store.TorrentRecord{InfoHash: taken, Name: "[Best] Show - 04 [720p].mkv", AnimeID: 1, EpKey: "4", TotalSize: 1 << 29})
	w := watcherWith(st,
		release(taken, "[Best] Show - 04 [720p].mkv", 500),
		release("3333333333333333333333333333333333333333", "[Other] Show - 04 [1080p].mkv", 900),
	).WithDownloader(NewDownloader(st, nil, nil, discard()))
	w.Poll(ctx)
	if queued, _ := st.QueuedDownloads(ctx); len(queued) != 0 {
		t.Fatalf("queued %+v; only a fix replaces a taken episode unless a wait is set", queued)
	}

	st.SetAnimePref(ctx, 1, "autodownload.wait_hours", "3")
	w.lookedAt = nil
	w.Poll(ctx)
	if queued, _ := st.QueuedDownloads(ctx); len(queued) != 1 || queued[0].InfoHash != "3333333333333333333333333333333333333333" {
		t.Fatalf("queued %+v, want the 1080p over the taken 720p", queued)
	}
}

func TestAWaitNeverSwapsForSeeders(t *testing.T) {
	st := prefetchStore(t)
	setAiring(t, st, 5, time.Now().Add(time.Hour))
	ctx := context.Background()
	st.SetAnimePref(ctx, 1, "autodownload.enabled", "true")
	st.SetAnimePref(ctx, 1, "autodownload.wait_hours", "3")
	const taken = "1111111111111111111111111111111111111111"
	st.RecordNotified(ctx, taken, 1, 4)
	st.RecordTorrent(ctx, store.TorrentRecord{InfoHash: taken, Name: "[Best] Show - 04 [1080p].mkv", AnimeID: 1, EpKey: "4", TotalSize: 1 << 30})
	w := watcherWith(st,
		release(taken, "[Best] Show - 04 [1080p].mkv", 20),
		release("3333333333333333333333333333333333333333", "[Other] Show - 04 [1080p].mkv", 900),
	).WithDownloader(NewDownloader(st, nil, nil, discard()))
	w.Poll(ctx)
	if queued, _ := st.QueuedDownloads(ctx); len(queued) != 0 {
		t.Fatalf("queued %+v; a better-seeded equal isn't an upgrade", queued)
	}
}

func TestAutoDownloadWaitsForThePreferredGroup(t *testing.T) {
	st := prefetchStore(t)
	setAiring(t, st, 5, time.Now().Add(time.Hour))
	ctx := context.Background()
	st.SetAnimePref(ctx, 1, "autodownload.enabled", "true")
	st.SetAnimePref(ctx, 1, "autodownload.wait_hours", "6")
	st.SetSetting(ctx, "release.prefer_groups", `["Best"]`)
	idx := &fixedIndexer{results: []indexer.Torrent{release(deadHash, "[Other] Show - 04 [1080p].mkv", 900)}}
	w := NewWatcher(st, NewFinder(st, idx, discard()), discard()).WithDownloader(NewDownloader(st, nil, nil, discard()))

	w.Poll(ctx)
	if queued, _ := st.QueuedDownloads(ctx); len(queued) != 0 {
		t.Fatalf("queued %+v while the wait runs", queued)
	}
	if waits, _ := st.Waits(ctx, 0); len(waits) != 1 || waits[0].Episode != 4 {
		t.Fatalf("waits = %+v, want episode 4", waits)
	}

	idx.results = append(idx.results, release(goodHash, "[Best] Show - 04 [1080p].mkv", 40))
	w.Poll(ctx)
	queued, _ := st.QueuedDownloads(ctx)
	if len(queued) != 1 || queued[0].Episode != 4 || queued[0].InfoHash != "" {
		t.Fatalf("queued %+v, want episode 4 without a release pinned by hand", queued)
	}
	if waits, _ := st.Waits(ctx, 0); len(waits) != 0 {
		t.Errorf("the wait outlived its episode: %+v", waits)
	}
}

func airsNext(t *testing.T, st *store.Store, next int, airs *time.Time) {
	t.Helper()
	episodes, current, status := 12, "CURRENT", "RELEASING"
	a := store.Anime{ID: 1, Romaji: "Show", Synonyms: "[]", Genres: "[]", Episodes: &episodes, Status: &status}
	if airs != nil {
		at := int(airs.Unix())
		a.NextEpisode, a.NextAiringAt = &next, &at
	}
	if _, err := st.ImportList(context.Background(), []store.Anime{a},
		[]store.Entry{{ID: 11, AnimeID: 1, Status: &current, Progress: 3}}, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
}

func TestADelayedEpisodeIsAnnounced(t *testing.T) {
	st := prefetchStore(t)
	ctx := context.Background()
	soon, later := time.Now().Add(time.Hour), time.Now().Add(49*time.Hour)
	airsNext(t, st, 5, &soon)
	airsNext(t, st, 5, &later)
	w := watcherWith(st)
	w.Poll(ctx)
	w.Poll(ctx)
	var delays []store.Notification
	for _, n := range notifications(t, st) {
		if n.Kind == store.NotifyDelay {
			delays = append(delays, n)
		}
	}
	if len(delays) != 1 || delays[0].Title != "Show · Episode 5 delayed" || delays[0].Body != "A new date is set" || delays[0].Payload["nowAt"] == nil {
		t.Fatalf("delay notifications = %+v, want one naming the new date", delays)
	}
	if d, ok := st.ShowDelay(ctx, 1); !ok || d.Episode != 5 || d.WasAt != soon.Unix() {
		t.Errorf("show delay = %+v, %v", d, ok)
	}
}

func TestADroppedDateIsADelayAndAFinaleIsNot(t *testing.T) {
	st := prefetchStore(t)
	ctx := context.Background()
	soon, later := time.Now().Add(time.Hour), time.Now().Add(9*24*time.Hour)
	airsNext(t, st, 5, &soon)
	airsNext(t, st, 5, nil)
	w := watcherWith(st)
	w.Poll(ctx)
	airsNext(t, st, 5, &later)
	w.Poll(ctx)
	if got := delayAlerts(t, st); len(got) != 2 {
		t.Fatalf("delay notifications %+v, want no date then the new one", got)
	}

	fin := prefetchStore(t)
	aired := time.Now().Add(-time.Hour)
	airsNext(t, fin, 12, &aired)
	airsNext(t, fin, 12, nil)
	if d, err := fin.UnannouncedDelays(ctx); err != nil || len(d) != 0 {
		t.Fatalf("a finale read as a delay: %+v, %v", d, err)
	}
}

func delayAlerts(t *testing.T, st *store.Store) []store.Notification {
	t.Helper()
	return slices.DeleteFunc(notifications(t, st), func(n store.Notification) bool { return n.Kind != store.NotifyDelay })
}

func TestEarlierDelayAlertsSayWhatTheNewestSays(t *testing.T) {
	st := prefetchStore(t)
	ctx := context.Background()
	soon := time.Now().Add(time.Hour)
	later, latest := soon.Add(7*24*time.Hour), soon.Add(14*24*time.Hour)
	airsNext(t, st, 5, &soon)
	w := watcherWith(st)
	for told, date := range []*time.Time{nil, &later, &latest, nil} {
		airsNext(t, st, 5, date)
		w.Poll(ctx)
		alerts := delayAlerts(t, st)
		if len(alerts) != told+1 {
			t.Fatalf("%d delay alerts, want %d", len(alerts), told+1)
		}
		for i, a := range alerts {
			body, at := "No new date yet", any(nil)
			if date != nil {
				body, at = "A new date is set", float64(date.Unix())
			}
			if a.Body != body || a.Payload["nowAt"] != at || a.Payload["wasAt"] == nil {
				t.Errorf("after change %d alert %d says %q %v, want %q %v", told+1, i, a.Body, a.Payload, body, at)
			}
			if a.Read != (i > 0) {
				t.Errorf("after change %d alert %d read = %v; want only the newest new", told+1, i, a.Read)
			}
		}
	}
}

func TestAWantedEpisodeDownloadsWhenOut(t *testing.T) {
	st := prefetchStore(t)
	ctx := context.Background()
	setAiring(t, st, 4, time.Now().Add(time.Hour))
	if err := st.SetAnimePref(ctx, 1, "autodownload.want", "4"); err != nil {
		t.Fatal(err)
	}
	idx := &fixedIndexer{}
	w := NewWatcher(st, NewFinder(st, idx, discard()), discard()).WithDownloader(NewDownloader(st, nil, nil, discard()))
	w.Poll(ctx)
	if queued, _ := st.QueuedDownloads(ctx); len(queued) != 0 {
		t.Fatalf("queued %+v before it aired", queued)
	}

	setAiring(t, st, 5, time.Now().Add(time.Hour))
	idx.results = []indexer.Torrent{release(goodHash, "[Best] Show - 04 [1080p].mkv", 500)}
	w.Poll(ctx)
	if queued, _ := st.QueuedDownloads(ctx); len(queued) != 1 || queued[0].Episode != 4 {
		t.Fatalf("queued %+v, want episode 4", queued)
	}
	if f, _ := st.FollowOf(ctx, 1); f.Wanted != 0 {
		t.Errorf("still wanted after it was taken: %+v", f)
	}

	setAiring(t, st, 6, time.Now().Add(time.Hour))
	idx.results = append(idx.results, release(deadHash, "[Best] Show - 05 [1080p].mkv", 500))
	w.Poll(ctx)
	if queued, _ := st.QueuedDownloads(ctx); len(queued) != 1 {
		t.Fatalf("queued %+v; only the asked-for episode downloads", queued)
	}
}

func TestAWantedEpisodeSkipsTheWait(t *testing.T) {
	st := prefetchStore(t)
	ctx := context.Background()
	setAiring(t, st, 5, time.Now().Add(time.Hour))
	st.SetAnimePref(ctx, 1, "autodownload.enabled", "true")
	st.SetAnimePref(ctx, 1, "autodownload.wait_hours", "6")
	st.SetAnimePref(ctx, 1, "autodownload.want", "4")
	w := watcherWith(st, release(goodHash, "[Other] Show - 04 [720p].mkv", 500)).WithDownloader(NewDownloader(st, nil, nil, discard()))
	w.Poll(ctx)
	if queued, _ := st.QueuedDownloads(ctx); !slices.ContainsFunc(queued, func(q store.QueuedDownload) bool { return q.Episode == 4 }) {
		t.Fatalf("queued %+v, want the asked episode 4 at once", queued)
	}
}

func TestAWantedEpisodeIsTheOneTakenWhenLaterOnesAired(t *testing.T) {
	st := prefetchStore(t)
	ctx := context.Background()
	setAiring(t, st, 7, time.Now().Add(time.Hour))
	st.SetAnimePref(ctx, 1, "autodownload.want", "4")
	idx := &fixedIndexer{results: []indexer.Torrent{
		release(goodHash, "[Best] Show - 04 [1080p].mkv", 500),
		release(deadHash, "[Best] Show - 06 [1080p].mkv", 500),
	}}
	w := NewWatcher(st, NewFinder(st, idx, discard()), discard()).WithDownloader(NewDownloader(st, nil, nil, discard()))
	w.Poll(ctx)
	if queued, _ := st.QueuedDownloads(ctx); len(queued) != 1 || queued[0].Episode != 4 {
		t.Fatalf("queued %+v, want episode 4 alone", queued)
	}
	if f, _ := st.FollowOf(ctx, 1); f.Wanted != 0 {
		t.Errorf("still wanted after it was taken: %+v", f)
	}
}

func TestAHandPickedOrStartedEpisodeIsNeverSwapped(t *testing.T) {
	for _, c := range []struct {
		name    string
		manual  bool
		started bool
	}{{"picked by hand", true, false}, {"being watched", false, true}} {
		st := prefetchStore(t)
		setAiring(t, st, 5, time.Now().Add(time.Hour))
		ctx := context.Background()
		st.SetAnimePref(ctx, 1, "autodownload.enabled", "true")
		st.SetAnimePref(ctx, 1, "autodownload.wait_hours", "3")
		const taken = "1111111111111111111111111111111111111111"
		st.RecordNotified(ctx, taken, 1, 4)
		st.RecordTorrent(ctx, store.TorrentRecord{InfoHash: taken, Name: "[Best] Show - 04 [720p].mkv", AnimeID: 1, EpKey: "4",
			TotalSize: 1 << 29, Manual: c.manual})
		if c.started {
			st.SavePlayback(ctx, store.PlaybackState{AnimeID: 1, EpKey: "4", Position: 300, Duration: 1400, Played: 10})
		}
		w := watcherWith(st,
			release(taken, "[Best] Show - 04 [720p].mkv", 500),
			release("3333333333333333333333333333333333333333", "[Other] Show - 04 [1080p].mkv", 900),
		).WithDownloader(NewDownloader(st, nil, nil, discard()))
		w.Poll(ctx)
		if queued, _ := st.QueuedDownloads(ctx); len(queued) != 0 {
			t.Errorf("%s: queued %+v over the taken copy", c.name, queued)
		}
	}
}

func TestAHoldEndsWhenAutoDownloadIsTurnedOff(t *testing.T) {
	st := prefetchStore(t)
	setAiring(t, st, 5, time.Now().Add(time.Hour))
	ctx := context.Background()
	st.SetAnimePref(ctx, 1, "autodownload.enabled", "true")
	st.SetAnimePref(ctx, 1, "autodownload.wait_hours", "6")
	st.SetSetting(ctx, "release.prefer_groups", `["Best"]`)
	idx := &fixedIndexer{results: []indexer.Torrent{release(deadHash, "[Other] Show - 04 [1080p].mkv", 900)}}
	w := NewWatcher(st, NewFinder(st, idx, discard()), discard()).WithDownloader(NewDownloader(st, nil, nil, discard()))
	w.Poll(ctx)
	if waits, _ := st.Waits(ctx, 0); len(waits) != 1 {
		t.Fatalf("waits = %+v, want episode 4 held", waits)
	}
	st.SetAnimePref(ctx, 1, "autodownload.enabled", "false")
	w.Poll(ctx)
	if waits, _ := st.Waits(ctx, 0); len(waits) != 0 {
		t.Errorf("the hold outlived auto-download: %+v", waits)
	}
}

func TestNotifyMeFollowsTheWatchsRules(t *testing.T) {
	st := prefetchStore(t)
	ctx := context.Background()
	setAiring(t, st, 5, time.Now().Add(time.Hour))
	if f, _ := st.FollowOf(ctx, 1); !f.On || f.Because != "watching" {
		t.Fatalf("a show on Watching: %+v", f)
	}
	if err := st.SetNotify(ctx, 1, false); err != nil {
		t.Fatal(err)
	}
	if f, _ := st.FollowOf(ctx, 1); f.On {
		t.Fatalf("turned off, yet %+v", f)
	}
	follows, _ := st.Follows(ctx)
	if !slices.ContainsFunc(follows, func(f store.Follow) bool { return f.AnimeID == 1 }) {
		t.Fatal("a watching show with alerts off must still be checked for releases")
	}
	if err := st.SetNotify(ctx, 1, true); err != nil {
		t.Fatal(err)
	}
	if f, _ := st.FollowOf(ctx, 1); !f.On || f.Because != "followed" {
		t.Fatalf("turned on again: %+v", f)
	}
}

func TestPreviewTakesNothing(t *testing.T) {
	st := prefetchStore(t)
	setAiring(t, st, 5, time.Now().Add(time.Hour))
	ctx := context.Background()
	w := watcherWith(st, release(goodHash, "[Best] Show - 04 [1080p].mkv", 500)).WithDownloader(NewDownloader(st, nil, nil, discard()))
	if rows, err := w.Preview(ctx); err != nil || len(rows) != 0 {
		t.Fatalf("rows %+v, %v; no show has auto-download on", rows, err)
	}

	st.SetAnimePref(ctx, 1, "autodownload.enabled", "true")
	rows, err := w.Preview(ctx)
	if err != nil || len(rows) != 1 || rows[0].State != "download" || rows[0].Episode != 4 || rows[0].Release == "" {
		t.Fatalf("rows %+v, %v; want episode 4 to download", rows, err)
	}
	st.SetAnimePref(ctx, 1, "autodownload.wait_hours", "3")
	st.SetSetting(ctx, "release.prefer_groups", `["Other"]`)
	if rows, _ := w.Preview(ctx); rows[0].State != "wait" || !strings.Contains(rows[0].Reason, "Other at 1080p") {
		t.Fatalf("rows %+v; want a wait for the preferred group", rows)
	}

	if queued, _ := st.QueuedDownloads(ctx); len(queued) != 0 || st.EpisodeFetched(ctx, 1, 4) || len(notifications(t, st)) != 0 {
		t.Fatal("the preview took, recorded or announced something")
	}
	if waits, _ := st.Waits(ctx, 0); len(waits) != 0 {
		t.Fatalf("the preview started a wait: %+v", waits)
	}
}

func TestCatchUpLeavesABacklogAlone(t *testing.T) {
	st := prefetchStore(t)
	setAiring(t, st, 10, time.Now().Add(time.Hour))
	ctx := context.Background()
	if err := st.SetAnimePref(ctx, 1, "autodownload.enabled", "true"); err != nil {
		t.Fatal(err)
	}
	var releases []indexer.Torrent
	for ep := 4; ep <= 9; ep++ {
		releases = append(releases, release(fmt.Sprintf("%040d", ep), fmt.Sprintf("[Best] Show - %02d [1080p].mkv", ep), 500))
	}
	w := watcherWith(st, releases...).WithDownloader(NewDownloader(st, nil, nil, discard()))
	for range 2 {
		w.Poll(ctx)
	}
	queued, err := st.QueuedDownloads(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if len(queued) != 1 || queued[0].Episode != 9 {
		t.Errorf("queued %+v, want episode 9 alone", queued)
	}
}

func TestWatcherIsQuietWhenTheViewerIsUpToDate(t *testing.T) {
	st := prefetchStore(t)
	setAiring(t, st, 5, time.Now().Add(time.Hour))
	ctx := context.Background()
	if _, err := st.MarkWatched(ctx, 1, 4); err != nil {
		t.Fatal(err)
	}
	w := watcherWith(st, release(goodHash, "[Best] Show - 04 [1080p].mkv", 500), release(deadHash, "[Best] Show - 05 [1080p].mkv", 500))
	if rep, _ := w.Poll(ctx); rep.Notified != 0 || len(notifications(t, st)) != 0 {
		t.Fatalf("announced an episode already watched or not yet aired: %+v", rep)
	}
}

func finishedShow(t *testing.T, ended time.Time, progress int) *store.Store {
	t.Helper()
	st := prefetchStore(t)
	episodes, current := 12, "CURRENT"
	if _, err := st.ImportList(context.Background(),
		[]store.Anime{{ID: 1, Romaji: "Show", Synonyms: "[]", Genres: "[]", Episodes: &episodes, EndDate: ended.Format("2006-01-02")}},
		[]store.Entry{{ID: 11, AnimeID: 1, Status: &current, Progress: progress}}, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	return st
}

func TestWatcherIsSilentAboutAShowFinishedLongAgo(t *testing.T) {
	st := finishedShow(t, time.Now().AddDate(0, 0, -30), 3)
	ctx := context.Background()
	w := watcherWith(st, release(goodHash, "[Best] Show - 04 [1080p].mkv", 500), release(deadHash, "[Best] Show - 12 [1080p].mkv", 500))
	for range 3 {
		if rep, _ := w.Poll(ctx); rep.Notified != 0 || len(notifications(t, st)) != 0 {
			t.Fatalf("an old episode was announced: %+v", rep)
		}
	}
}

func TestWatcherAnnouncesTheFinaleOfAShowThatJustEnded(t *testing.T) {
	st := finishedShow(t, time.Now().AddDate(0, 0, -1), 11)
	ctx := context.Background()
	w := watcherWith(st, release(goodHash, "[Best] Show - 12 [1080p].mkv", 500))
	rep, _ := w.Poll(ctx)
	if got := notifications(t, st); rep.Notified != 1 || len(got) != 1 || episodeOf(got[0]) != 12 {
		t.Fatalf("report = %+v, notifications = %+v; want the finale announced", rep, got)
	}
}

func TestWatcherChecksAShowMutedOnItsPageSilently(t *testing.T) {
	st := watchedShow(t, time.Now().Add(-time.Hour))
	ctx := context.Background()
	if err := st.SetAnimePref(ctx, 1, "notify.enabled", "false"); err != nil {
		t.Fatal(err)
	}
	quietlyFound(t, st)
}

func TestWatcherIsQuietWhenNotificationsAreOff(t *testing.T) {
	st := watchedShow(t, time.Now().Add(-time.Hour))
	ctx := context.Background()
	if err := st.SetSetting(ctx, "notify.enabled", "false"); err != nil {
		t.Fatal(err)
	}
	quietlyFound(t, st)
}

func quietlyFound(t *testing.T, st *store.Store) {
	t.Helper()
	ctx := context.Background()
	w := watcherWith(st, release(goodHash, "[Best] Show - 05 [1080p].mkv", 500))
	rep, _ := w.Poll(ctx)
	if rep.Checked != 1 || rep.Found != 1 || rep.Notified != 0 || len(notifications(t, st)) != 0 {
		t.Fatalf("want checked and found without a notification, got %+v", rep)
	}
	if ready, _ := st.ReadyEpisodes(ctx, []int{1}); !ready[[2]int{1, 5}] {
		t.Error("the found episode isn't ready to play")
	}
}
