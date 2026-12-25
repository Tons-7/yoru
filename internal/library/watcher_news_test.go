package library

import (
	"testing"
	"time"

	"yoru/internal/indexer"
	"yoru/internal/store"
)

func releasedAgo(from, to int, ago time.Duration) []indexer.Torrent {
	out := releasesOf(from, to)
	for i := range out {
		out[i].Published = time.Now().Add(-ago)
	}
	return out
}

func readyNow(t *testing.T, st *store.Store, episode int) bool {
	t.Helper()
	ready, err := st.ReadyEpisodes(t.Context(), []int{1})
	if err != nil {
		t.Fatal(err)
	}
	return ready[[2]int{1, episode}]
}

func TestAnEpisodeOutBeforeTheShowWasAddedIsNotAnnounced(t *testing.T) {
	st := prefetchStore(t)
	ctx := t.Context()
	watchedAnime(t, st, dated(12, 10, time.Now().Add(2*day)), 0)
	idx := &fixedIndexer{results: releasedAgo(9, 9, 5*day)}
	w := NewWatcher(st, NewFinder(st, idx, discard()), discard())
	w.Poll(ctx)
	w.Poll(ctx)
	if got := notifications(t, st); len(got) != 0 {
		t.Fatalf("notifications %+v, want none for an episode five days old", got)
	}
	if !readyNow(t, st, 9) {
		t.Error("episode 9 isn't ready to play")
	}

	watchedAnime(t, st, dated(12, 11, time.Now().Add(6*day)), 0)
	idx.results = releasedAgo(10, 10, 3*day)
	w.finder = NewFinder(st, idx, discard())
	w.Poll(ctx)
	if got := notifications(t, st); len(got) != 1 || episodeOf(got[0]) != 10 {
		t.Fatalf("notifications %+v, want the next episode announced, however late it was found", got)
	}
}

func TestAnOldEpisodeStaysQuietWhenTheFirstLookFails(t *testing.T) {
	st := prefetchStore(t)
	ctx := t.Context()
	watchedAnime(t, st, dated(12, 10, time.Now().Add(2*day)), 0)
	NewWatcher(st, NewFinder(st, brokenIndexer{}, discard()), discard()).Poll(ctx)
	watcherWith(st, releasedAgo(9, 9, 5*day)...).Poll(ctx)
	if got := notifications(t, st); len(got) != 0 || !readyNow(t, st, 9) {
		t.Fatalf("notifications %+v, ready %v; want it found without an alert", got, readyNow(t, st, 9))
	}
}

func TestAFreshEpisodeOfAShowJustAddedIsAnnounced(t *testing.T) {
	st := prefetchStore(t)
	watchedAnime(t, st, dated(12, 10, time.Now().Add(6*day)), 0)
	watcherWith(st, releasedAgo(9, 9, day)...).Poll(t.Context())
	if got := notifications(t, st); len(got) != 1 || episodeOf(got[0]) != 9 {
		t.Fatalf("notifications %+v, want episode 9, out since yesterday", got)
	}
}

func TestAPremiereMissedWhileYoruWasOffIsAnnounced(t *testing.T) {
	st := prefetchStore(t)
	ctx := t.Context()
	watchedAnime(t, st, dated(12, 1, time.Now().Add(time.Hour)), 0)
	w := watcherWith(st, releasedAgo(1, 1, 4*day)...)
	w.Poll(ctx)
	watchedAnime(t, st, dated(12, 2, time.Now().Add(3*day)), 0)
	w.Poll(ctx)
	if got := notifications(t, st); len(got) != 1 || episodeOf(got[0]) != 1 {
		t.Fatalf("notifications %+v, want the premiere of a show followed before it", got)
	}
}

func TestOnlyWhatCameOutAfterTheFollowCounts(t *testing.T) {
	now := time.Now()
	film := store.Follow{AnimeID: 1, Episodes: 1, FollowedAt: now.Add(-90 * day).Unix()}
	if since := alertsSince(film, 0, 1, nil); since.Unix() != film.FollowedAt {
		t.Errorf("alerts since %v, want since it was followed", since)
	}
	film.FollowedAt = now.Unix()
	if since := alertsSince(film, 0, 1, nil); now.Sub(since) < oldNews-time.Minute || now.Sub(since) > oldNews+time.Minute {
		t.Errorf("alerts since %v, want two days back", since)
	}
}

func TestAnEpisodeBeingWatchedIsNotAnnounced(t *testing.T) {
	for _, c := range []struct {
		name, releases, taken string
		alerts                int
	}{
		{"in Japanese", "sub", "[Best] Show - 04 [1080p].mkv", 0},
		{"in Japanese while waiting for the dub", "dub", "[Other] Show - 04 [1080p].mkv", 1},
		{"dubbed", "dub", "[Best] Show - 04 [1080p][Dual Audio].mkv", 0},
	} {
		t.Run(c.name, func(t *testing.T) {
			st := prefetchStore(t)
			ctx := t.Context()
			setAiring(t, st, 5, time.Now().Add(time.Hour))
			if err := st.SetSetting(ctx, "notify.releases", c.releases); err != nil {
				t.Fatal(err)
			}
			if err := st.RecordTorrent(ctx, store.TorrentRecord{InfoHash: otherHash, Name: c.taken, AnimeID: 1, EpKey: "4", TotalSize: 1 << 30}); err != nil {
				t.Fatal(err)
			}
			if _, err := st.SavePlayback(ctx, store.PlaybackState{AnimeID: 1, EpKey: "4", Position: 300, Duration: 1400, Played: 10}); err != nil {
				t.Fatal(err)
			}
			w := watcherWith(st, release(goodHash, "[Best] Show - 04 [1080p][Dual Audio].mkv", 500))
			w.Poll(ctx)
			w.Poll(ctx)
			if got := notifications(t, st); len(got) != c.alerts {
				t.Errorf("notifications %+v, want %d", got, c.alerts)
			}
			if !readyNow(t, st, 4) {
				t.Error("the episode isn't recorded as out")
			}
		})
	}
}

func TestEpisodesOutTogetherShareAnAlertThatOpensTheFirst(t *testing.T) {
	for _, c := range []struct {
		name           string
		next, progress int
		releases       []indexer.Torrent
		played         string
		auto           bool
		episode        int
		title          string
	}{
		{name: "two at a premiere", next: 3, releases: releasedAgo(1, 2, time.Hour), episode: 1, title: "Episodes 1 and 2 are available"},
		{name: "three at a premiere", next: 4, releases: releasedAgo(1, 3, time.Hour), episode: 1, title: "Episodes 1 to 3 are available"},
		{name: "two downloaded by themselves", next: 3, releases: releasedAgo(1, 2, time.Hour), auto: true, episode: 1, title: "Episodes 1 and 2 are available"},
		{name: "two later on", next: 7, progress: 4, releases: releasedAgo(5, 6, time.Hour), episode: 5, title: "Episodes 5 and 6 are available"},
		{name: "a week apart", next: 3, releases: append(releasedAgo(1, 1, 7*day), releasedAgo(2, 2, time.Hour)...), episode: 2, title: "Episode 2 is available"},
		{name: "only the last one found", next: 3, releases: releasedAgo(2, 2, time.Hour), episode: 2, title: "Episode 2 is available"},
		{name: "the first already started", next: 3, releases: releasedAgo(1, 2, time.Hour), played: "1", episode: 2, title: "Episode 2 is available"},
	} {
		t.Run(c.name, func(t *testing.T) {
			st := prefetchStore(t)
			ctx := t.Context()
			watchedAnime(t, st, dated(12, c.next, time.Now().Add(6*day)), c.progress)
			idx := fixedIndexer{results: c.releases}
			w := NewWatcher(st, NewFinder(st, idx, discard()), discard())
			if c.auto {
				w = autoWatcher(t, st, idx)
			}
			if c.played != "" {
				if _, err := st.SavePlayback(ctx, store.PlaybackState{AnimeID: 1, EpKey: c.played, Position: 300, Duration: 1400, Played: 10}); err != nil {
					t.Fatal(err)
				}
			}
			w.Poll(ctx)
			w.Poll(ctx)
			got := notifications(t, st)
			if len(got) != 1 || episodeOf(got[0]) != c.episode || got[0].Title != c.title {
				t.Fatalf("notifications %+v, want one: %q", got, c.title)
			}
			last := c.next - 1
			if through, _ := got[0].Payload["through"].(float64); c.episode < last && int(through) != last {
				t.Errorf("payload %+v, want it to reach episode %d", got[0].Payload, last)
			}
			for ep := c.episode; ep <= last; ep++ {
				if !readyNow(t, st, ep) {
					t.Errorf("episode %d isn't recorded as out", ep)
				}
			}
			if c.auto && len(episodesQueued(t, st)) != 2 {
				t.Errorf("queued %v, want both", episodesQueued(t, st))
			}
		})
	}
}
