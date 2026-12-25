package library

import (
	"context"
	"errors"
	"slices"
	"strings"
	"testing"
	"time"

	"yoru/internal/indexer"
	"yoru/internal/player"
	"yoru/internal/score"
	"yoru/internal/store"
)

func quickRace(t *testing.T) {
	t.Helper()
	old := raceStagger
	raceStagger = 10 * time.Millisecond
	t.Cleanup(func() { raceStagger = old })
}

func TestCancelledRaceDiscardsWhatWarmed(t *testing.T) {
	quickRace(t)
	grace, poll := abortGrace, abortPoll
	abortGrace, abortPoll = time.Second, 20*time.Millisecond
	t.Cleanup(func() { abortGrace, abortPoll = grace, poll })
	engine := newFakeEngine()
	engine.slow[goodHash] = 5 * time.Second
	p := newPlayback(t, engine, []indexer.Torrent{
		release(goodHash, "[Best] Sousou no Frieren - 01 [1080p BluRay].mkv", 900),
		release(otherHash, "[Worse] Sousou no Frieren - 01 [720p].mkv", 50),
	})

	ctx, cancel := context.WithCancel(context.Background())
	go func() {
		defer cancel()
		warmed := func() bool {
			engine.mu.Lock()
			defer engine.mu.Unlock()
			return len(engine.added) == 2 && slices.Contains(engine.sent, otherHash)
		}
		for end := time.Now().Add(4 * time.Second); !warmed(); time.Sleep(10 * time.Millisecond) {
			if time.Now().After(end) {
				t.Error("the worse release never warmed")
				return
			}
		}
		time.Sleep(300 * time.Millisecond)
	}()
	if _, _, _, _, _, err := p.attach(ctx, PlayRequest{AnimeID: 1, Episode: 1, Season: 1, Prefs: score.DefaultPreferences()}); !errors.Is(err, context.Canceled) {
		t.Fatalf("attach = %v, want the cancel", err)
	}
	time.Sleep(300 * time.Millisecond)
	if engine.wasDeleted(otherHash) {
		t.Fatal("the warmed release was deleted before a retry could use it")
	}
	if engine.wasDeleted(goodHash) {
		t.Fatal("the release still connecting was deleted before a retry could use it")
	}
	eventually(t, "both releases to be discarded", func() bool { return engine.wasDeleted(otherHash) && engine.wasDeleted(goodHash) })
}

func TestTheStageGoesBackToSearchingWhenAHeldReleaseIsGivenUp(t *testing.T) {
	engine := newFakeEngine(goodHash)
	engine.ids[1] = goodHash
	p := newPlayback(t, engine, nil)
	ctx := context.Background()
	name := "[Group] Sousou no Frieren - 01 [1080p].mkv"
	if err := p.store.RecordTorrent(ctx, store.TorrentRecord{
		InfoHash: goodHash, EngineID: 1, Name: name, Title: name, AnimeID: 1, EpKey: "1", FilePath: name, TotalSize: 1 << 30,
	}); err != nil {
		t.Fatal(err)
	}
	p.EnterStage(1, 1, Stage{Step: "search"})
	req := PlayRequest{AnimeID: 1, Episode: 1, Season: 1, Prefs: score.DefaultPreferences()}
	rec, found, err := p.store.PlayableForEpisode(ctx, 1, "1")
	if err != nil || !found {
		t.Fatalf("held release: found %v, %v", found, err)
	}
	if _, ok, err := p.resumeHeld(ctx, req, rec, found); ok || err != nil {
		t.Fatalf("a dead release resumed: %v, %v", ok, err)
	}
	if engine.isPaused(1) {
		t.Fatal("the held release was never tried")
	}
	if s, _ := p.Stage(1, 1); s.Step != "search" || s.Release != "" {
		t.Fatalf("stage = %+v, want a plain search", s)
	}
}

func TestAFailedCandidateDoesNotHoldTheNextBack(t *testing.T) {
	old := raceStagger
	raceStagger = 3 * time.Second
	t.Cleanup(func() { raceStagger = old })
	engine := newFakeEngine(goodHash)
	p := newPlayback(t, engine, []indexer.Torrent{
		release(goodHash, "[Dead] Sousou no Frieren - 01 [1080p].mkv", 900),
		release(otherHash, "[Live] Sousou no Frieren - 01 [1080p].mkv", 50),
	})

	start := time.Now()
	rel, _, _, _, _, err := p.attach(context.Background(), PlayRequest{AnimeID: 1, Episode: 1, Season: 1, Prefs: score.DefaultPreferences()})
	if err != nil || rel.Torrent.InfoHash != otherHash {
		t.Fatalf("attach = %s, %v", rel.Torrent.InfoHash, err)
	}
	if took := time.Since(start); took >= raceStagger {
		t.Fatalf("took %v: the dead candidate held the live one back for the whole stagger", took)
	}
}

func TestPlayerExitReleasesTheEpisode(t *testing.T) {
	engine := newFakeEngine()
	engine.ids[1] = goodHash
	engine.ids[2] = otherHash
	p := newPlayback(t, engine, nil)
	ctx := context.Background()
	if err := p.store.SetSetting(ctx, "cache.prefetch_full", "false"); err != nil {
		t.Fatal(err)
	}
	if err := p.store.RecordTorrent(ctx, store.TorrentRecord{
		InfoHash: goodHash, EngineID: 1, Name: "[Group] Sousou no Frieren - 05 [1080p].mkv", AnimeID: 1, EpKey: "5", FilePath: "x.mkv", TotalSize: 100,
	}); err != nil {
		t.Fatal(err)
	}
	if err := p.store.PinCache(ctx, goodHash, 0, true); err != nil {
		t.Fatal(err)
	}
	p.yieldMu.Lock()
	p.yielded = []string{otherHash}
	p.yieldMu.Unlock()
	engine.paused[2] = true

	pl := &fakePlayer{events: make(chan player.Event, 2)}
	pl.events <- player.Event{Kind: player.EventPosition, Position: 10, Duration: 1400}
	pl.events <- player.Event{Kind: player.EventExit}
	close(pl.events)
	p.track(pl, desktopRun{animeID: 1, episode: 5, season: 1})

	entries, _ := p.store.CacheEntries(ctx)
	for _, e := range entries {
		if e.Pinned {
			t.Fatal("the episode stayed pinned after the player closed")
		}
	}
	if !engine.isPaused(1) {
		t.Error("with keep-whole-episode off, the download kept running after the player closed")
	}
	if engine.isPaused(2) {
		t.Error("the download that yielded to the episode was not resumed")
	}
}

func TestLeavingAnEpisodeTheQueueLoadsResumesTheOthers(t *testing.T) {
	engine := newFakeEngine()
	engine.ids[1] = goodHash
	engine.ids[2] = otherHash
	p := newPlayback(t, engine, nil)
	ctx := t.Context()
	if err := p.store.RecordTorrent(ctx, store.TorrentRecord{
		InfoHash: goodHash, EngineID: 1, Name: "[Group] Sousou no Frieren - 05 [1080p].mkv", AnimeID: 1, EpKey: "5", FilePath: "x.mkv", TotalSize: 100,
	}); err != nil {
		t.Fatal(err)
	}
	if err := p.store.PinCache(ctx, goodHash, 0, true); err != nil {
		t.Fatal(err)
	}
	p.yielded = []string{otherHash}
	engine.paused[2] = true

	p.LeftToQueue(ctx, 1, 5)

	if engine.isPaused(1) {
		t.Error("the episode the queue still loads was paused")
	}
	if engine.isPaused(2) {
		t.Error("the download that made room for the episode stays paused")
	}
}

func TestStaleTrackerDoesNotUnpin(t *testing.T) {
	for _, tc := range []struct {
		name           string
		anime, episode int
		pinned         bool
	}{
		{"nothing newer is known", 0, 0, true},
		{"the same episode opened again", 1, 5, true},
		{"the next episode opened", 1, 6, false},
		{"the same number of another show opened", 2, 5, false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			engine := newFakeEngine()
			engine.ids[1] = goodHash
			p := newPlayback(t, engine, nil)
			ctx := context.Background()
			if err := p.store.RecordTorrent(ctx, store.TorrentRecord{
				InfoHash: goodHash, EngineID: 1, Name: "x", AnimeID: 1, EpKey: "5", FilePath: "x.mkv", TotalSize: 100,
			}); err != nil {
				t.Fatal(err)
			}
			if err := p.store.PinCache(ctx, goodHash, 0, true); err != nil {
				t.Fatal(err)
			}

			old := &fakePlayer{events: make(chan player.Event, 1)}
			gen := p.trackGen.Load()
			p.trackEp.Store(uint64(tc.anime)<<32 | uint64(tc.episode))
			done := make(chan struct{})
			go func() { p.track(old, desktopRun{animeID: 1, episode: 5, season: 1, gen: gen}); close(done) }()
			p.trackGen.Add(1)
			old.events <- player.Event{Kind: player.EventExit}
			close(old.events)
			<-done

			entries, _ := p.store.CacheEntries(ctx)
			if len(entries) != 1 || entries[0].Pinned != tc.pinned {
				t.Fatalf("entries = %+v, want episode 5 pinned: %v", entries, tc.pinned)
			}
		})
	}
}

func TestHandPickLeavesThePreparedReleaseAlone(t *testing.T) {
	quickRace(t)
	engine := newFakeEngine()
	p := newPlayback(t, engine, []indexer.Torrent{
		release(goodHash, "[Best] Sousou no Frieren - 01 [1080p].mkv", 900),
		release(otherHash, "[Other] Sousou no Frieren - 01 [1080p].mkv", 50),
	})
	pref := NewPrefetcher(p.store, p.finder, p.torrent, discard())
	p.WithPrefetcher(pref)
	resolved := score.Rank([]score.Candidate{{Torrent: release(goodHash, "[Best] Sousou no Frieren - 01 [1080p].mkv", 900), Confirmed: true}}, score.DefaultPreferences())[0]
	pref.storePrepared(1, 1, resolved)

	if _, _, _, _, _, err := p.attach(context.Background(), PlayRequest{AnimeID: 1, Episode: 1, Season: 1, Prefs: score.DefaultPreferences(), InfoHash: otherHash}); err != nil {
		t.Fatal(err)
	}
	if _, ok := pref.TakePrepared(1, 1); !ok {
		t.Fatal("the hand pick consumed the release resolved for the ordinary play")
	}
}

func TestAReleaseNoSiteListsPlaysByItsHash(t *testing.T) {
	quickRace(t)
	for name, sites := range map[string]indexer.Source{"not listed": fixedIndexer{}, "no sites": nil} {
		engine := newFakeEngine()
		p := newPlayback(t, engine, nil)
		p.finder = NewFinder(p.store, sites, discard())
		play := func(episode int) (*Session, error) {
			return p.Start(context.Background(), PlayRequest{AnimeID: 1, Episode: episode, Season: 1,
				Prefs: score.DefaultPreferences(), InfoHash: goodHash})
		}
		session, err := play(1)
		if err != nil || session.InfoHash != goodHash || session.Title != "Frieren - 01.mkv" {
			t.Fatalf("%s: session %+v, %v; want the room's release with the torrent's own name", name, session, err)
		}
		if _, err := play(2); err == nil || strings.Contains(err.Error(), goodHash) {
			t.Fatalf("%s: episode 2 from a torrent of episode 1: %v", name, err)
		}
	}
}

func TestQueueStandsDownWhenAStreamOpensAsItStarts(t *testing.T) {
	d, st, _ := workerQueueWith(t, release(otherHash, "[Group] Show - 02 [1080p].mkv", 50))
	ctx := context.Background()
	if _, err := st.Enqueue(ctx, 1, 1, []int{2}); err != nil {
		t.Fatal(err)
	}
	d.mu.Lock()
	d.watching["1-9"] = struct{}{}
	d.mu.Unlock()

	if !d.step(ctx) {
		t.Fatal("step did nothing")
	}
	rows, _ := st.QueuedDownloads(ctx)
	if len(rows) != 1 || rows[0].State != "pending" {
		t.Fatalf("rows = %+v, want the episode back in line", rows)
	}
}

func TestDubNotificationAfterTheSubArrives(t *testing.T) {
	st := airingStore(t, 6, time.Now().Add(-time.Hour).Unix(), 5)
	ctx := context.Background()
	if err := st.SetSetting(ctx, "notify.releases", "dub"); err != nil {
		t.Fatal(err)
	}
	for key, value := range map[string]string{"autodownload.enabled": "true", "audio.prefer": "either"} {
		if err := st.SetAnimePref(ctx, 7, key, value); err != nil {
			t.Fatal(err)
		}
	}
	source := &fixedIndexer{results: []indexer.Torrent{
		release("1111111111111111111111111111111111111111", "[Group] Bleach - Sennen Kessen-hen - Kashin Tan - 06 [1080p].mkv", 40),
	}}
	w := NewWatcher(st, NewFinder(st, source, discard()), discard()).
		WithDownloader(NewDownloader(st, NewPrefetcher(st, nil, nil, discard()), nil, discard()))
	rep, err := w.Poll(ctx)
	if err != nil || rep.Notified != 0 || rep.Downloaded != 1 {
		t.Fatalf("sub only: report = %+v, %v; want it downloaded and nobody told", rep, err)
	}
	source.results = append(source.results,
		release("2222222222222222222222222222222222222222", "[Group] Bleach - Sennen Kessen-hen - Kashin Tan - 06 [1080p][English Dub].mkv", 40))
	if rep, err = w.Poll(ctx); err != nil || rep.Found != 0 {
		t.Fatalf("the next poll: report = %+v, %v; want the episode left alone for now", rep, err)
	}
	was := recheckWanted
	recheckWanted = 0
	t.Cleanup(func() { recheckWanted = was })
	rep, err = w.Poll(ctx)
	if err != nil || rep.Notified != 1 || rep.Downloaded != 0 {
		t.Fatalf("dub out: report = %+v, %v; want it announced and not queued twice", rep, err)
	}
}

func TestAutoDownloadFollowsTheShowNotTheNotifyFilter(t *testing.T) {
	st := airingStore(t, 6, time.Now().Add(-time.Hour).Unix(), 5)
	ctx := context.Background()
	if err := st.SetAnimePref(ctx, 7, "audio.prefer", "dub"); err != nil {
		t.Fatal(err)
	}
	if err := st.SetAnimePref(ctx, 7, "autodownload.enabled", "true"); err != nil {
		t.Fatal(err)
	}
	source := fixedIndexer{results: []indexer.Torrent{
		release("1111111111111111111111111111111111111111", "[Group] Bleach - Sennen Kessen-hen - Kashin Tan - 06 [1080p][English Dub].mkv", 40),
	}}
	w := NewWatcher(st, NewFinder(st, source, discard()), discard()).
		WithDownloader(NewDownloader(st, NewPrefetcher(st, nil, nil, discard()), nil, discard()))
	rep, err := w.Poll(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if rep.Found != 1 || rep.Downloaded != 1 {
		t.Fatalf("report = %+v, want the dub episode queued", rep)
	}
	if rep.Notified != 0 {
		t.Errorf("notified %d times about a release the notify filter does not cover", rep.Notified)
	}
}
