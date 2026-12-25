package library

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"slices"
	"sync/atomic"
	"testing"
	"time"

	"yoru/internal/indexer"
	"yoru/internal/score"
	"yoru/internal/store"
	"yoru/internal/torrent"
)

func pausedPack(t *testing.T) (*Playback, *fakeEngine) {
	t.Helper()
	engine := newFakeEngine()
	p := withFetcher(newPlayback(t, engine, nil))
	engine.ids[7], engine.paused[7] = goodHash, true
	for file, ep := range map[int]string{0: "2", 4: "5"} {
		if err := p.store.RecordTorrent(t.Context(), store.TorrentRecord{InfoHash: goodHash, EngineID: 7, Name: "[Best] Sousou no Frieren (01-12) [1080p]",
			AnimeID: 1, EpKey: ep, FileIndex: file, FilePath: "Sousou no Frieren - 0" + ep + ".mkv", TotalSize: 1 << 30}); err != nil {
			t.Fatal(err)
		}
	}
	return p, engine
}

func TestAnEpisodeReadiedFromAPlayingPackGoesIfItIsNotPlayed(t *testing.T) {
	ctx := t.Context()
	engine := newFakeEngine()
	var deleted atomic.Int32
	mux := http.NewServeMux()
	mux.Handle("/", engine.handler())
	mux.HandleFunc("POST /torrents/{id}/files/0/delete", func(w http.ResponseWriter, r *http.Request) {
		deleted.Add(1)
		w.Write([]byte(`{}`))
	})
	srv := httptest.NewServer(mux)
	t.Cleanup(srv.Close)
	p := newPlayback(t, engine, []indexer.Torrent{release(packHash, "[Pack] Sousou no Frieren - 02 [1080p].mkv", 80)})
	p.torrent = torrent.NewClient(srv.URL)
	p = withFetcher(p).WithCache(NewCache(p.store, p.torrent, t.TempDir(), discard()))
	engine.ids[60] = packHash
	if err := p.store.RecordTorrent(ctx, store.TorrentRecord{InfoHash: packHash, EngineID: 60, Name: "[Pack] Sousou no Frieren",
		AnimeID: 1, EpKey: "1", FileIndex: 1, FilePath: "Sousou no Frieren - 01.mkv", TotalSize: 1 << 30}); err != nil {
		t.Fatal(err)
	}
	if err := p.store.PinCache(ctx, packHash, 1, true); err != nil {
		t.Fatal(err)
	}

	ready := func() store.ReadiedFile {
		t.Helper()
		if _, err := p.ReadyNext(ctx, 1, 1); err != nil {
			t.Fatal(err)
		}
		list, err := p.store.ReadiedFiles(ctx)
		if err != nil || len(list) != 1 || list[0].EpKey != "2" || list[0].Wanted {
			t.Fatalf("readied %+v, %v; want episode 2, wanted by nobody", list, err)
		}
		return list[0]
	}
	f := ready()
	if p.store.HeldEpisode(ctx, 1, 2) {
		t.Error("an episode only loaded ahead counts as one you have")
	}
	parts, err := p.store.DownloadParts(ctx)
	if err != nil || !slices.ContainsFunc(parts[packHash], func(d store.DownloadPart) bool { return d.EpKey == "2" && d.Readied > 0 }) {
		t.Errorf("parts %+v, %v; episode 2 looks paused by hand", parts, err)
	}
	if n, err := p.TidyReadied(ctx); n != 0 || err != nil {
		t.Fatalf("removed %d within the hour, %v", n, err)
	}

	if err := p.store.PinPlaying(ctx, 1, "2", packHash, f.FileIndex); err != nil {
		t.Fatal(err)
	}
	if list, _ := p.store.ReadiedFiles(ctx); len(list) != 0 {
		t.Errorf("episode 2 played and is still marked to go: %+v", list)
	}

	if err := p.store.PinCache(ctx, packHash, f.FileIndex, false); err != nil {
		t.Fatal(err)
	}
	if err := p.store.MarkFileReadied(ctx, packHash, f.FileIndex, time.Now().Add(-2*time.Hour).Unix()); err != nil {
		t.Fatal(err)
	}
	if n, err := p.TidyReadied(ctx); n != 1 || err != nil || deleted.Load() != 1 || len(engine.deleted) != 0 {
		t.Errorf("removed %d (%v), %d files, whole torrents %v; want episode 2's file alone", n, err, deleted.Load(), engine.deleted)
	}
	if _, held, _ := p.store.TorrentForEpisode(ctx, 1, "2"); held {
		t.Error("episode 2 still sits in the list")
	}
	if _, held, _ := p.store.TorrentForEpisode(ctx, 1, "1"); !held {
		t.Error("the episode being watched was dropped")
	}
}

func TestReadyingLeavesAPausedPackSomeoneStarted(t *testing.T) {
	ctx := t.Context()
	p, engine := pausedPack(t)
	engine.included[7] = []bool{false, false, false, false, true}
	if err := p.store.PinCache(ctx, goodHash, 4, true); err != nil {
		t.Fatal(err)
	}
	if _, err := p.ReadyNext(ctx, 1, 1); err != nil {
		t.Fatal(err)
	}
	if engine.isPaused(7) {
		t.Error("the pack was paused under the one watching episode 5")
	}
	if !slices.Contains(engine.filed, "7/0 exclude") {
		t.Errorf("files %v; the readied episode keeps downloading", engine.filed)
	}
}

func TestReadyingLeavesAnEpisodeTheQueueStarted(t *testing.T) {
	ctx := t.Context()
	p, engine := pausedPack(t)
	if _, err := p.store.Enqueue(ctx, 1, 1, []int{2}); err != nil {
		t.Fatal(err)
	}
	if _, ok, err := p.store.NextQueued(ctx); err != nil || !ok {
		t.Fatalf("claimed %v, %v", ok, err)
	}
	if _, err := p.ReadyNext(ctx, 1, 1); err != nil {
		t.Fatal(err)
	}
	if engine.isPaused(7) || slices.Contains(engine.filed, "7/0 exclude") {
		t.Errorf("paused %v, files %v; the queue's download was put to rest", engine.isPaused(7), engine.filed)
	}
}

func TestADownloadResumedByHandGoesOnAfterARestart(t *testing.T) {
	for _, tc := range []struct {
		name      string
		allPaused bool
		goesOn    bool
	}{
		{"paused to make room when Yoru closed", false, true},
		{"everything paused", true, false},
	} {
		st, engine, launch := quietFixture(t)
		episode(t, st, goodHash, 1, 7, 1)
		engine.ids[1], engine.paused[1] = goodHash, true
		if err := st.SetHandResumed(t.Context(), goodHash, true); err != nil {
			t.Fatal(err)
		}
		if tc.allPaused {
			if err := launch().SetPaused(t.Context(), true); err != nil {
				t.Fatal(err)
			}
		}
		launch().Quiet(context.Background())
		if goesOn := !engine.isPaused(1); goesOn != tc.goesOn {
			t.Errorf("%s: goes on %v, want %v", tc.name, goesOn, tc.goesOn)
		}
	}
}

func TestLeftoversAreQuietOnceTheEngineAnswers(t *testing.T) {
	wasEvery, wasFor := quietRecheck, quietFor
	quietRecheck, quietFor = 10*time.Millisecond, 30*time.Millisecond
	t.Cleanup(func() { quietRecheck, quietFor = wasEvery, wasFor })

	engine := newFakeEngine()
	engine.ids[4] = goodHash
	var up atomic.Bool
	var asked atomic.Int32
	real := inProcess(engine.handler())
	d := quietDownloader(t, roundTrip(func(r *http.Request) (*http.Response, error) {
		if !up.Load() {
			asked.Add(1)
			return nil, errors.New("connection refused")
		}
		return real.RoundTrip(r)
	}))
	episode(t, d.store, goodHash, 1, 7, 1)
	ctx, cancel := context.WithCancel(t.Context())
	defer cancel()
	d.Quiet(ctx)
	time.Sleep(4 * quietFor)
	before := asked.Load()
	eventually(t, "the engine to be asked past the usual limit", func() bool { return asked.Load() > before })
	up.Store(true)
	eventually(t, "the leftover to be paused", func() bool { return engine.isPaused(4) })
	eventually(t, "the download to be matched with the engine", func() bool {
		rec, _, _ := d.store.TorrentForEpisode(ctx, 7, "1")
		return rec.EngineID == 4
	})
}

func TestADriveOfUnknownSizeIsNotFull(t *testing.T) {
	was := diskSpace
	t.Cleanup(func() { diskSpace = was })
	d, _ := pausableQueue(t)
	d.dir = t.TempDir()
	total := int64(0)
	diskSpace = func(string) (int64, int64, string, error) { return 0, total, "/mnt/pool", nil }
	if !d.roomy() {
		t.Error("a drive that doesn't say its size holds the queue as full")
	}
	total = 1 << 40
	if d.roomy() {
		t.Error("a full drive lets downloads start")
	}
}

func TestDownloadNowLeavesTheOldReleasePaused(t *testing.T) {
	for _, chosen := range []string{otherHash, goodHash} {
		d, st := pausableQueue(t)
		ctx := t.Context()
		if err := st.RecordTorrent(ctx, store.TorrentRecord{InfoHash: goodHash, EngineID: 1, Name: "[Old] Show - 01.mkv",
			AnimeID: 1, EpKey: "1", FilePath: "Show - 01.mkv", TotalSize: 100}); err != nil {
			t.Fatal(err)
		}
		d.SetUserPaused(goodHash, true)
		if _, err := st.Enqueue(ctx, 1, 1, []int{1}); err != nil {
			t.Fatal(err)
		}
		if set, err := st.SetQueuedRelease(ctx, 1, "1", chosen, "Show - 01"); err != nil || !set {
			t.Fatalf("set %v, %v", set, err)
		}
		if moved, err := d.Now(ctx, 1, "1"); err != nil || !moved {
			t.Fatalf("moved %v, %v", moved, err)
		}
		if paused, want := d.PausedByHand(goodHash), chosen != goodHash; paused != want {
			t.Errorf("release %.4s chosen: the paused one stays paused %v, want %v", chosen, paused, want)
		}
	}
}

func TestDownloadNowNeedsRoomForItselfOnly(t *testing.T) {
	d, st := pausableQueue(t)
	d.dir = t.TempDir()
	was := freeSpace
	t.Cleanup(func() { freeSpace = was })
	freeSpace = func(string) (int64, string, error) { return MinFree + MinFree/2, "D:", nil }
	if _, err := st.Enqueue(t.Context(), 1, 1, []int{1, 2, 3}); err != nil {
		t.Fatal(err)
	}
	runningFrom(t, d, 2)
	if ep, _ := runningFrom(t, d, 2); ep != 0 {
		t.Fatalf("episode %d started by itself without room", ep)
	}
	d.force(1, "3")
	if ep, how := runningFrom(t, d, 2); ep != 3 || how != onPurpose {
		t.Errorf("started %d as %v; want episode 3, asked for by hand", ep, how)
	}
}

func TestOnlySoManySlowDownloadsRunBesideEachOther(t *testing.T) {
	d, st := pausableQueue(t)
	if _, err := st.Enqueue(t.Context(), 1, 1, []int{1, 2, 3, 4, 5, 6, 7}); err != nil {
		t.Fatal(err)
	}
	for want := 1; want <= 1+slowExtra; want++ {
		ep, _ := runningFrom(t, d, 1)
		if ep != want {
			t.Fatalf("started %d beside the slow ones, want episode %d", ep, want)
		}
		d.markSlow(1, ep)
	}
	if ep, _ := runningFrom(t, d, 1); ep != 0 {
		t.Errorf("episode %d started past the cap", ep)
	}
	d.force(1, "7")
	if ep, _ := runningFrom(t, d, 1); ep != 7 {
		t.Errorf("started %d; Download now has to pass the cap", ep)
	}
}

func TestADownloadNothingWorksOnGoesBackInLine(t *testing.T) {
	d, st := pausableQueue(t)
	ctx := t.Context()
	if _, err := st.Enqueue(ctx, 1, 1, []int{1, 2}); err != nil {
		t.Fatal(err)
	}
	for range 2 {
		if _, ok, err := st.NextQueued(ctx); err != nil || !ok {
			t.Fatalf("claimed %v, %v", ok, err)
		}
	}
	d.track(&inFlight{animeID: 1, epKey: "2", stop: func() {}})
	d.requeueStray(ctx)
	states := map[string]string{}
	for _, q := range queued(t, st) {
		states[q.EpKey] = q.State
	}
	if states["1"] != "pending" || states["2"] != "active" {
		t.Errorf("states %v; want the abandoned one back in line and the running one alone", states)
	}
}

func TestASlowPackFinishesTheEpisodeItBeganFirst(t *testing.T) {
	d, _, engine := slowPackQueue(t, twoEpisodes...)
	ctx := t.Context()
	p := d.prefetch
	d.mu.Lock()
	d.running[lineKey(1, "2")] = &inFlight{animeID: 1, epKey: "2", turn: 1}
	d.running[lineKey(1, "3")] = &inFlight{animeID: 1, epKey: "3", turn: 2}
	d.mu.Unlock()
	claim := func(ep string, file int) *leadClaim {
		c := p.claimLead("pack", store.EpisodeRef{AnimeID: 1, EpKey: ep}, file)
		p.keepLead(ctx, 50, "pack", nil)
		return c
	}
	first := claim("2", 1)
	claim("3", 2)
	p.dropLead(ctx, 50, "pack", first)
	claim("2", 1)
	engine.mu.Lock()
	defer engine.mu.Unlock()
	if last := engine.posts[len(engine.posts)-1]; last != "POST /torrents/50/files/1/first" {
		t.Errorf("after a slow round the pack goes on with %q, want the episode it began", last)
	}
}

func TestASpeedLimitIsSharedByEveryDownload(t *testing.T) {
	_, st := pausableQueue(t)
	p := NewPrefetcher(st, nil, nil, discard())
	if p.limitIsWhy(t.Context(), 100) {
		t.Error("no limit is set, and it is blamed")
	}
	if err := st.SetSetting(t.Context(), "downloads.limit_bytes", "300"); err != nil {
		t.Fatal(err)
	}
	p.claimWhile(goodHash)
	if p.limitIsWhy(t.Context(), 100) {
		t.Error("one download has the whole limit, three times what it needs")
	}
	p.claimWhile(otherHash)
	if !p.limitIsWhy(t.Context(), 100) {
		t.Error("two downloads share the limit, and the release is blamed for it")
	}
}

func TestALookupFromBeforeThePackIsDone(t *testing.T) {
	files := twoEpisodes
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/torrents" {
			json.NewEncoder(w).Encode(map[string]any{"torrents": []map[string]any{{"id": 50, "info_hash": packHash, "name": "pack"}}})
			return
		}
		list := make([]map[string]any, len(files))
		for i, name := range files {
			list[i] = map[string]any{"name": name, "length": 1 << 30, "included": true}
		}
		json.NewEncoder(w).Encode(map[string]any{"info_hash": packHash, "name": "pack", "files": list})
	}))
	t.Cleanup(srv.Close)
	ctx := t.Context()
	for _, tc := range []struct {
		name, found string
		files       []string
		stays       bool
	}{
		{"another group's release", otherHash, twoEpisodes, false},
		{"the pack itself", packHash, twoEpisodes, true},
		{"only a single episode came in", otherHash, twoEpisodes[:1], true},
	} {
		files = tc.files
		_, st := pausableQueue(t)
		p := NewPrefetcher(st, nil, torrent.NewClient(srv.URL), discard())
		p.storePrepared(1, 2, score.Result{Candidate: score.Candidate{Torrent: release(tc.found, "Show - 02", 9)}})
		got := p.prepared[prepareKey(1, 2)]
		got.held = map[string]bool{}
		p.prepared[prepareKey(1, 2)] = got
		recordPack(t, st, packHash, "1")
		p.dropBeforePack(ctx, 1, 2)
		if stays := len(p.takeRanked(1, 2)) > 0; stays != tc.stays {
			t.Errorf("%s: kept %v, want %v", tc.name, stays, tc.stays)
		}
	}
}

func TestAPackOfFilmsGivesTheFilmAskedFor(t *testing.T) {
	st := gardenStore(t)
	ctx := t.Context()
	f := NewFinder(st, fixedIndexer{}, discard())
	files := []torrent.File{
		{Name: "[Judas] Kara no Kyoukai - 01 - Fukan Fuukei.mkv", Length: 500 << 20},
		{Name: "[Judas] Kara no Kyoukai - 06 - Boukyaku Rokuon.mkv", Length: 650 << 20},
	}
	f.filmSeries(ctx, knkCh6)
	if _, i, ok := pickFile(files, f.byHash(ctx, knkCh6, 1, 0, goodHash)); !ok || i != 1 {
		t.Errorf("picked file %d, %v; want film 6", i, ok)
	}
	if file, ok := f.PackView(ctx, knkCh6).pick(files, []int{1}); !ok || file.Length != 650<<20 {
		t.Errorf("offered %+v, %v; want the size of film 6", file, ok)
	}
}
