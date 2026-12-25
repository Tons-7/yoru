package library

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"yoru/internal/indexer"
	"yoru/internal/parse"
	"yoru/internal/player"
	"yoru/internal/score"
	"yoru/internal/store"
	"yoru/internal/torrent"
	"yoru/internal/transcode"
)

type countedIndexer struct {
	fixedIndexer
	searches atomic.Int32
}

func (c *countedIndexer) Search(ctx context.Context, q indexer.Query) ([]indexer.Torrent, error) {
	c.searches.Add(1)
	return c.fixedIndexer.Search(ctx, q)
}

func askFor(episode int) PlayRequest {
	return PlayRequest{AnimeID: 1, Episode: episode, Season: 1, Prefs: score.DefaultPreferences()}
}

func withFetcher(p *Playback) *Playback {
	return p.WithPrefetcher(NewPrefetcher(p.store, p.finder, p.torrent, discard()))
}

func holding(t *testing.T, p *Playback, engine *fakeEngine, id int, hash, title string, episode string) {
	t.Helper()
	engine.ids[id] = hash
	if err := p.store.RecordTorrent(context.Background(), store.TorrentRecord{InfoHash: hash, EngineID: id, Name: title,
		AnimeID: 1, EpKey: episode, FilePath: title, TotalSize: 1 << 30}); err != nil {
		t.Fatal(err)
	}
}

func TestAnEpisodeAlreadyDownloadedDoesNotWaitForALookup(t *testing.T) {
	engine := newFakeEngine()
	engine.finished[goodHash] = true
	p := withFetcher(newPlayback(t, engine, nil))
	holding(t, p, engine, 7, goodHash, "[Best] Sousou no Frieren - 01 [1080p].mkv", "1")
	if err := p.store.SetCacheBytes(context.Background(), goodHash, 0, 1<<30, true); err != nil {
		t.Fatal(err)
	}
	p.prefetch.running[prepareKey(1, 1)] = make(chan struct{})
	begun := time.Now()
	if _, err := p.Start(context.Background(), askFor(1)); err != nil {
		t.Fatal(err)
	}
	if took := time.Since(begun); took > 5*time.Second {
		t.Errorf("a finished episode took %s to open while its better copy was looked up", took)
	}
}

func TestAReleaseFoundAheadIsRacedAgainstTheOnesAfterIt(t *testing.T) {
	quickRace(t)
	engine := newFakeEngine(deadHash)
	p := withFetcher(newPlayback(t, engine, nil))
	ranked := score.Rank([]score.Candidate{
		{Torrent: release(deadHash, "[Dead] Sousou no Frieren - 01 [1080p].mkv", 900), Confirmed: true},
		{Torrent: release(goodHash, "[Live] Sousou no Frieren - 01 [1080p].mkv", 50), Confirmed: true},
	}, score.DefaultPreferences())
	p.prefetch.storePrepared(1, 1, ranked...)
	rel, _, _, _, _, err := p.attach(context.Background(), askFor(1))
	if err != nil || rel.Torrent.InfoHash != goodHash {
		t.Fatalf("attach = %s, %v; want the second release found ahead", rel.Torrent.InfoHash, err)
	}
}

func TestTheOtherAudioComesFromYourSecondFile(t *testing.T) {
	p, _ := desktopPlayback(t)
	ctx := t.Context()
	dir := t.TempDir()
	var files []store.LocalFile
	for _, name := range []string{"[Group] Show - 05 [1080p].mkv", "[Group] Show - 05 [1080p][Dual Audio].mkv"} {
		path := filepath.Join(dir, name)
		if err := os.WriteFile(path, make([]byte, 1024), 0o644); err != nil {
			t.Fatal(err)
		}
		files = append(files, store.LocalFile{Path: path, Size: 1024, AnimeID: 10, Episode: 5, Season: 1, Confidence: 1})
	}
	if _, err := p.store.SaveLocalFiles(ctx, 77, files); err != nil {
		t.Fatal(err)
	}
	for _, chosen := range []bool{true, false} {
		req := PlayRequest{AnimeID: 10, Episode: 5, Season: 1, AudioChosen: chosen, Prefs: score.DefaultPreferences()}
		req.Prefs.Audio = "dub"
		session, ok, err := p.startLocal(ctx, req)
		if err != nil || !ok {
			t.Fatalf("found %v, %v", ok, err)
		}
		if session.LocalPath != files[1].Path {
			t.Errorf("chosen on the page %v: opened %s, want %s", chosen, session.LocalPath, files[1].Path)
		}
	}
}

func TestALookupAheadThatLostItsBestQualityIsNotUsed(t *testing.T) {
	quickRace(t)
	engine := newFakeEngine()
	p := withFetcher(newPlayback(t, engine, []indexer.Torrent{
		release(goodHash, "[Live] Sousou no Frieren - 01 [1080p].mkv", 50),
	}))
	var found []score.Candidate
	for hash, title := range map[string]string{
		deadHash: "[Slow] Sousou no Frieren - 01 [1080p].mkv", otherHash: "[Small] Sousou no Frieren - 01 [720p].mkv",
	} {
		found = append(found, score.Candidate{Torrent: release(hash, title, 50), Release: parse.Parse(title), Confirmed: true})
	}
	p.prefetch.storePrepared(1, 1, score.Rank(found, score.DefaultPreferences())...)
	p.prefetch.ruleOut(1, 2, deadHash)
	got, _, _, _, _, err := p.attach(context.Background(), askFor(1))
	if err != nil || got.Torrent.InfoHash != goodHash || wasAdded(engine, otherHash) {
		t.Fatalf("attach = %s, %v; want a fresh search, not the smaller release found ahead", got.Torrent.InfoHash, err)
	}
}

func TestARawPickedByHandOpensAgain(t *testing.T) {
	engine := newFakeEngine()
	p := newPlayback(t, engine, nil)
	const raw = "[Ohys-Raws] Sousou no Frieren - 01 (TX 1280x720 MPEG2).ts"
	rec := store.TorrentRecord{Name: raw, FilePath: raw}
	if !askFor(1).rulesOut(rec) {
		t.Fatal("a raw nobody picked was let through")
	}
	rec.Picked = true
	if askFor(1).rulesOut(rec) {
		t.Fatal("the raw picked by hand is ruled out")
	}
	holding(t, p, engine, 7, goodHash, raw, "1")
	req := askFor(1)
	req.InfoHash = goodHash
	if _, err := p.Start(context.Background(), req); err != nil {
		t.Fatal(err)
	}
	session, err := p.Start(context.Background(), askFor(1))
	if err != nil || session.InfoHash != goodHash {
		t.Fatalf("opened again: %+v, %v; want the picked raw", session, err)
	}
}

func TestPickingTheReleaseAlreadyHeldIsRemembered(t *testing.T) {
	engine := newFakeEngine()
	engine.finished[otherHash] = true
	p := newPlayback(t, engine, nil)
	ctx := context.Background()
	holding(t, p, engine, 8, otherHash, "[Old] Sousou no Frieren - 01 [1080p].mkv", "1")
	if err := p.store.SetCacheBytes(ctx, otherHash, 0, 1<<30, true); err != nil {
		t.Fatal(err)
	}
	holding(t, p, engine, 7, goodHash, "[Best] Sousou no Frieren - 01 [1080p].mkv", "1")
	req := askFor(1)
	req.InfoHash = goodHash
	session, err := p.Start(ctx, req)
	if err != nil || session.InfoHash != goodHash {
		t.Fatalf("session %+v, %v; want the picked release", session, err)
	}
	if rec, _, _ := p.store.PlayableForEpisode(ctx, 1, "1"); rec.InfoHash != goodHash || !rec.Picked || !rec.Manual {
		t.Errorf("recorded %+v; the choice is forgotten", rec)
	}
}

func TestTheStageTellsCheckingFromWaiting(t *testing.T) {
	if s := arriving("a", torrent.Stats{State: "initializing"}); s.Step != "checking" {
		t.Errorf("a file being checked is shown as %q", s.Step)
	}
	if s := arriving("a", torrent.Stats{State: "live"}); s.Step != "data" || !s.Asked {
		t.Errorf("stage = %+v, want people asked for data", s)
	}

	was := stagePoll
	stagePoll = 10 * time.Millisecond
	t.Cleanup(func() { stagePoll = was })
	engine := newFakeEngine()
	engine.trickle[goodHash] = 600 * time.Millisecond
	p := newPlayback(t, engine, []indexer.Torrent{release(goodHash, "[Slow] Sousou no Frieren - 01 [1080p].mkv", 40)})
	done := make(chan error, 1)
	go func() { _, err := p.Start(context.Background(), askFor(1)); done <- err }()
	eventually(t, "the people sharing it to be counted before the first bytes play", func() bool {
		s, _ := p.Stage(1, 1)
		return s.Step == "data" && s.Asked && s.Peers == 4
	})
	if err := <-done; err != nil {
		t.Fatal(err)
	}
}

func TestDownloadsPausedForAnEpisodeSurviveASilentEngine(t *testing.T) {
	engine := newFakeEngine()
	p := newPlayback(t, engine, nil)
	engine.ids[50], engine.paused[50] = otherHash, true
	p.yielded = []string{otherHash}
	real := p.torrent
	p.torrent = torrent.NewClient("http://127.0.0.1:1")
	p.resumeYielded(context.Background())
	p.torrent = real
	p.resumeYielded(context.Background())
	if engine.isPaused(50) {
		t.Error("one unanswered call left the paused download paused for good")
	}
}

func TestABlockedSubtitledReleaseIsNotCalledARaw(t *testing.T) {
	raw := rawResult("[Ohys-Raws] Show - 07 (TX 1280x720 x264 AAC).mp4")
	prefs := score.DefaultPreferences()
	prefs.ExcludeTerms = []string{"group"}
	title := "[Group] Show - 07 [1080p].mkv"
	blocked := score.Rank([]score.Candidate{{Torrent: release(goodHash, title, 9), Release: parse.Parse(title)}}, prefs)[0]
	var missing *NoRelease
	err := noRelease(Candidates{Results: []score.Result{raw, blocked}, Queries: []string{"a"}}, PlayRequest{Episode: 7, Prefs: prefs}, true, 0)
	if !errors.As(err, &missing) || missing.RawTitle == "" {
		t.Fatalf("%v; the raw is not offered", err)
	}
	if missing.RawOnly || !strings.Contains(err.Error(), "change the settings") {
		t.Errorf("%v; a subtitled release is there and the settings hide it", err)
	}
}

func TestARawThatWouldBeRefusedIsNotOffered(t *testing.T) {
	title := "[Ohys-Raws] Show - 07 (TX 1280x720 x264 AAC).mp4"
	raw := rawResult(title)
	prefs := score.DefaultPreferences()
	prefs.AvoidGroups = []string{"Ohys-Raws"}
	var missing *NoRelease
	err := noRelease(Candidates{Results: []score.Result{raw}, Queries: []string{"a"}}, PlayRequest{Episode: 7, Prefs: prefs}, true, 0)
	if !errors.As(err, &missing) || missing.RawTitle != "" || missing.RawOnly {
		t.Errorf("%+v; a raw from a blocked group is offered and then refuses to play", missing)
	}
}

func TestASubtitleDelayIsKeptForItsGroupOnly(t *testing.T) {
	kept := `{"group":"Group","delay":-1.5}`
	for title, want := range map[string]float64{
		"[Group] Show - 01.mkv": -1.5, "[Other] Show - 01.mkv": 0, "Show - 01.mkv": 0,
	} {
		if got := keptDelay(kept, title); got != want {
			t.Errorf("%s: delay %v, want %v", title, got, want)
		}
	}
	if got := keptDelay("", "[Group] Show - 01.mkv"); got != 0 {
		t.Errorf("nothing kept: delay %v", got)
	}
	p, mpv := desktopPlayback(t)
	if err := p.store.SetAnimePref(t.Context(), 9, "subtitle.delay", kept); err != nil {
		t.Fatal(err)
	}
	session := &Session{AnimeID: 9, Episode: 1, Title: "[Group] Show - 01.mkv", StreamURL: "x"}
	if err := p.launch(t.Context(), byHand(9, 1), session); err != nil {
		t.Fatal(err)
	}
	if plays := mpv.played(); len(plays) != 1 || plays[0].SubDelay != -1.5 {
		t.Errorf("plays %+v; want the kept delay handed over", plays)
	}
}

func TestACancelledStartOpensNoPlayer(t *testing.T) {
	p, mpv := desktopPlayback(t)
	ctx, cancel := context.WithCancel(t.Context())
	h := heldProber{hold: "x", reached: make(chan struct{}), release: make(chan struct{})}
	p.WithProber(h)
	go func() { <-h.reached; cancel() }()
	err := p.launch(ctx, byHand(9, 1), &Session{AnimeID: 9, Episode: 1, Title: "Show - 01.mkv", StreamURL: "x"})
	if err == nil || len(mpv.played()) != 0 {
		t.Errorf("a cancelled start answered %v and opened %d players", err, len(mpv.played()))
	}
}

func TestAnEpisodeSeenToTheEndCountsWhenAnotherIsStarted(t *testing.T) {
	ctx := t.Context()
	p, _ := desktopPlayback(t)
	if _, err := p.store.SavePlayback(ctx, store.PlaybackState{AnimeID: 9, EpKey: "1", Position: 700, Duration: 1400, Played: 1300, Catchup: true}); err != nil {
		t.Fatal(err)
	}
	pl := &fakePlayer{events: make(chan player.Event)}
	done := make(chan struct{})
	gen := p.trackGen.Load()
	go func() { p.track(pl, desktopRun{animeID: 9, episode: 1, gen: gen}); close(done) }()
	pl.events <- at(700, 1400)
	pl.events <- at(701, 1400)
	pl.events <- at(1380, 1400)
	pl.events <- at(1381, 1400)
	p.trackGen.Add(1)
	select {
	case pl.events <- player.Event{Kind: player.EventExit}:
	case <-done:
	}
	<-done
	if progress, _ := p.store.ListProgress(ctx); progress[9] != 1 {
		t.Errorf("progress = %d after an episode seen to its end, want 1", progress[9])
	}
}

func TestChoosingTheBrowserMidwayStopsTheNextDesktopEpisode(t *testing.T) {
	p, mpv := desktopPlayback(t)
	end := player.Event{Kind: player.EventEnd, Reason: "eof", Position: 1395}
	if err := p.store.SetSetting(t.Context(), "playback.player", "browser"); err != nil {
		t.Fatal(err)
	}
	p.track(playing(at(1200, 1400), end), desktopRun{animeID: 9, episode: 1, season: 1, byDefault: true})
	if n := len(mpv.played()); n != 0 {
		t.Errorf("%d episodes opened in mpv after switching to the browser", n)
	}
	p.track(playing(at(1200, 1400), end), desktopRun{animeID: 9, episode: 1, season: 1})
	if n := len(mpv.played()); n != 1 {
		t.Errorf("%d plays; an evening started in mpv on purpose goes on there", n)
	}
}

func TestAShowOnlyOnMyAnimeListIsStillTheOnePlaying(t *testing.T) {
	p := &Playback{}
	p.trackEp.Store(uint64(uint32(0xffffffff))<<32 | 3)
	if id, episode, _ := p.External(); id != -1 || episode != 3 {
		t.Errorf("playing %d episode %d, want show -1 episode 3", id, episode)
	}
}

func TestASessionKeepsFolderPathsToItself(t *testing.T) {
	out, err := json.Marshal(Session{AnimeID: 1, LocalPath: `D:\Videos\Show - 01.mkv`})
	if err != nil || strings.Contains(string(out), "Videos") {
		t.Errorf("sent %s, %v; a phone sees the folders of the PC", out, err)
	}
}

func TestSavingAnEpisodeGetsNothingAfterItReady(t *testing.T) {
	engine := newFakeEngine()
	p := withFetcher(newPlayback(t, engine, []indexer.Torrent{release(goodHash, "[Live] Sousou no Frieren - 01 [1080p].mkv", 50)}))
	asked := func() bool {
		p.prefetch.mu.Lock()
		defer p.prefetch.mu.Unlock()
		_, ok := p.prefetch.attempted[prepareKey(1, 2)]
		return ok || p.prefetch.running[prepareKey(1, 2)] != nil
	}
	req := askFor(1)
	req.Keep = true
	if _, err := p.Start(context.Background(), req); err != nil {
		t.Fatal(err)
	}
	if asked() {
		t.Error("saving episode 1 looked up episode 2")
	}
	if _, err := p.Start(context.Background(), askFor(1)); err != nil {
		t.Fatal(err)
	}
	eventually(t, "episode 2 to be looked up while watching", asked)
}

func TestPlayGivesUpWaitingForAnUnfinishedLookup(t *testing.T) {
	was := prepareWait
	prepareWait = 50 * time.Millisecond
	t.Cleanup(func() { prepareWait = was })
	_, st := pausableQueue(t)
	p := NewPrefetcher(st, nil, nil, discard())
	p.running[prepareKey(1, 1)] = make(chan struct{})
	p.fetching = map[string]*inFlightFetch{fetchKey(1, 1): {added: make(chan struct{})}}
	done := make(chan struct{})
	go func() { p.AwaitPrepare(context.Background(), 1, 1); close(done) }()
	select {
	case <-done:
	case <-time.After(3 * time.Second):
		t.Fatal("play still waits long after its limit")
	}
}

func TestChangedRulesDropWhatWasLookedUp(t *testing.T) {
	_, st := pausableQueue(t)
	p := NewPrefetcher(st, nil, nil, discard())
	p.storePrepared(1, 2, score.Result{})
	p.attempted[prepareKey(1, 3)] = time.Now()
	p.PrefsChanged()
	if _, ok := p.TakePrepared(1, 2); ok || len(p.attempted) != 0 {
		t.Errorf("found ahead %v, %d remembered; the old choice is still used", ok, len(p.attempted))
	}
}

func TestAPickIsTakenFromTheListItWasPickedFrom(t *testing.T) {
	engine := newFakeEngine()
	p := newPlayback(t, engine, nil)
	sites := &countedIndexer{fixedIndexer: fixedIndexer{results: []indexer.Torrent{
		release(goodHash, "[Best] Sousou no Frieren - 01 [1080p].mkv", 900),
		release(otherHash, "[Other] Sousou no Frieren - 01 [1080p].mkv", 50),
	}}}
	p.finder = NewFinder(p.store, sites, discard())
	if _, err := p.finder.Find(context.Background(), Request{AnimeID: 1, Episode: 1, Season: 1, Prefs: score.DefaultPreferences()}); err != nil {
		t.Fatal(err)
	}
	before := sites.searches.Load()
	sites.results = nil
	req := askFor(1)
	req.InfoHash = otherHash
	got, _, err := p.candidates(context.Background(), req)
	if err != nil || len(got) != 1 || got[0].Torrent.InfoHash != otherHash || got[0].Torrent.Title == "" {
		t.Fatalf("candidates = %+v, %v; want the release picked from the list", got, err)
	}
	if n := sites.searches.Load(); n != before {
		t.Errorf("%d more searches for a release already on the list", n-before)
	}
}

func TestTheFinderForgetsOldLists(t *testing.T) {
	f := &Finder{}
	one := []score.Result{{Candidate: score.Candidate{Torrent: release(goodHash, "a", 1)}}}
	for i := range foundMost + 5 {
		f.remember(foundKey{1, i, 1}, one)
	}
	if len(f.found) > foundMost {
		t.Errorf("%d lists kept, want at most %d", len(f.found), foundMost)
	}
	if _, ok := f.remembered(foundKey{1, foundMost + 4, 1}, strings.ToUpper(goodHash)); !ok {
		t.Error("the newest list was dropped")
	}
	f.found[foundKey{1, 99, 1}] = foundMemo{results: one, at: time.Now().Add(-2 * foundKept)}
	if _, ok := f.remembered(foundKey{1, 99, 1}, goodHash); ok {
		t.Error("a list from long ago is still used")
	}
}

func TestRetryGoesOnToTheReleasesAfterTheDeadOnes(t *testing.T) {
	engine := newFakeEngine()
	var found []indexer.Torrent
	for i, hash := range []string{"a", "b", "c", "d", "e", "f"} {
		found = append(found, release(strings.Repeat(hash, 40), "[Group"+strings.ToUpper(hash)+"] Sousou no Frieren - 01 [1080p].mkv", 900-100*i))
	}
	p := newPlayback(t, engine, found)
	refusing := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		http.Error(w, "nobody has it", http.StatusGatewayTimeout)
	}))
	t.Cleanup(refusing.Close)
	p.torrent = torrent.NewClient(refusing.URL)
	fail := func(r score.Result) {
		t.Helper()
		if _, err := p.torrent.Inspect(context.Background(), r.Torrent.Magnet()); err == nil {
			t.Fatal("the release answered")
		}
	}
	first, _, err := p.candidates(context.Background(), askFor(1))
	if err != nil || len(first) != maxAttempts {
		t.Fatalf("candidates = %d, %v", len(first), err)
	}
	for _, r := range first {
		fail(r)
	}
	second, _, err := p.candidates(context.Background(), askFor(1))
	if err != nil || len(second) != 2 {
		t.Fatalf("a retry tries %d releases, %v; want the two that are left", len(second), err)
	}
	for _, r := range second {
		if slices.ContainsFunc(first, func(f score.Result) bool { return f.Torrent.InfoHash == r.Torrent.InfoHash }) {
			t.Errorf("%s is tried again", r.Torrent.Title)
		}
		fail(r)
	}
	if again, _, err := p.candidates(context.Background(), askFor(1)); err != nil || len(again) != maxAttempts {
		t.Errorf("with all of them dead a retry tries %d, %v; want the best ones again", len(again), err)
	}
}

func TestAQuietHeldReleaseIsSearchedAroundWhileItIsTried(t *testing.T) {
	quickWarm(t)
	peerProbeDeadline, headStall = 50*time.Millisecond, 700*time.Millisecond
	engine := newFakeEngine()
	engine.stuck[deadHash] = true
	p := newPlayback(t, engine, nil)
	sites := &countedIndexer{fixedIndexer: fixedIndexer{results: []indexer.Torrent{
		release(goodHash, "[Live] Sousou no Frieren - 01 [1080p].mkv", 50),
	}}}
	p.finder = NewFinder(p.store, sites, discard())
	holding(t, p, engine, 7, deadHash, "[Dead] Sousou no Frieren - 01 [1080p].mkv", "1")
	done := make(chan *Session, 1)
	go func() {
		session, err := p.Start(context.Background(), askFor(1))
		if err != nil {
			t.Error(err)
		}
		done <- session
	}()
	eventually(t, "a search while the held release is tried", func() bool { return sites.searches.Load() > 0 })
	select {
	case <-done:
		t.Error("the search only began after the held release was given up on")
	default:
	}
	if session := <-done; session != nil && session.InfoHash != goodHash {
		t.Errorf("plays %s, want the live one", session.InfoHash)
	}
}

func TestAReadyReleasePlaysWhenTheBetterOneSendsNothing(t *testing.T) {
	quickWarm(t)
	headStall = 8 * time.Second
	wasQuiet, wasPoll := raceQuiet, stagePoll
	raceQuiet, stagePoll = 300*time.Millisecond, 10*time.Millisecond
	t.Cleanup(func() { raceQuiet, stagePoll = wasQuiet, wasPoll })
	for _, tc := range []struct {
		name, better, want string
		silent             bool
	}{
		{"silent", "[Best] Sousou no Frieren - 01 [1080p BluRay].mkv", otherHash, true},
		{"arriving", "[Best] Sousou no Frieren - 01 [1080p BluRay].mkv", goodHash, false},
	} {
		engine := newFakeEngine()
		if tc.silent {
			engine.stuck[goodHash] = true
		} else {
			engine.trickle[goodHash] = 1200 * time.Millisecond
		}
		p := newPlayback(t, engine, []indexer.Torrent{
			release(goodHash, tc.better, 900),
			release(otherHash, "[Worse] Sousou no Frieren - 01 [1080p WEB].mkv", 50),
		})
		begun := time.Now()
		rel, _, _, _, _, err := p.attach(context.Background(), askFor(1))
		if err != nil || rel.Torrent.InfoHash != tc.want {
			t.Fatalf("%s: plays %s, %v; want %s", tc.name, rel.Torrent.InfoHash, err, tc.want)
		}
		if took := time.Since(begun); took > 5*time.Second {
			t.Errorf("%s: took %s", tc.name, took)
		}
	}
}

func TestPressingNextStopsTheEpisodeLeftBehind(t *testing.T) {
	engine := newFakeEngine()
	engine.slow[goodHash] = 400 * time.Millisecond
	p := withFetcher(newPlayback(t, engine, []indexer.Torrent{release(goodHash, "[Live] Sousou no Frieren - 02 [1080p].mkv", 50)}))
	ctx := context.Background()
	if err := p.store.SetSetting(ctx, "cache.prefetch_full", "false"); err != nil {
		t.Fatal(err)
	}
	holding(t, p, engine, 50, otherHash, "[Old] Sousou no Frieren - 01 [1080p].mkv", "1")
	done := make(chan error, 1)
	go func() { _, err := p.Start(ctx, askFor(2)); done <- err }()
	eventually(t, "episode 2 to be starting", func() bool { return p.startingShow(1) })
	p.Suspend(ctx, 1, 1)
	if engine.isPaused(50) {
		t.Error("the old episode was paused before the next one was there")
	}
	if err := <-done; err != nil {
		t.Fatal(err)
	}
	if !engine.isPaused(50) {
		t.Error("the episode left behind keeps downloading beside the next one")
	}
	if rec, _, _ := p.store.TorrentForEpisode(ctx, 1, "2"); engine.isPaused(rec.EngineID) {
		t.Error("the next episode was paused")
	}
}

func TestBackingOutLeavesAPackSomeoneElseStartedAlone(t *testing.T) {
	quickWarm(t)
	headStall = 8 * time.Second
	for _, watched := range []bool{false, true} {
		engine := newFakeEngine()
		engine.stuck[packHash] = true
		p := withFetcher(newPlayback(t, engine, []indexer.Torrent{release(packHash, "[Pack] Sousou no Frieren - 01 [1080p].mkv", 50)}))
		ctx := context.Background()
		engine.ids[60], engine.paused[60] = packHash, true
		started, cancel := context.WithCancel(ctx)
		done := make(chan struct{})
		go func() { p.Start(started, askFor(1)); close(done) }()
		eventually(t, "the pack to be started", func() bool { added, _ := engine.lists(); return slices.Contains(added, packHash) })
		engine.mu.Lock()
		engine.paused[60] = false
		engine.mu.Unlock()
		if watched {
			if err := p.store.RecordTorrent(ctx, store.TorrentRecord{InfoHash: packHash, EngineID: 60, Name: "pack",
				AnimeID: 1, EpKey: "5", FileIndex: 4, FilePath: "5.mkv"}); err != nil {
				t.Fatal(err)
			}
			if err := p.store.PinCache(ctx, packHash, 4, true); err != nil {
				t.Fatal(err)
			}
		}
		cancel()
		<-done
		if !watched {
			eventually(t, "the pack to be put back to paused", func() bool { return engine.isPaused(60) })
			continue
		}
		time.Sleep(500 * time.Millisecond)
		if engine.isPaused(60) {
			t.Error("the pack was paused under the one who started another episode of it")
		}
	}
}

func TestAnOwnFileIsJudgedByItsSoundNotItsName(t *testing.T) {
	p, _ := desktopPlayback(t)
	path := filepath.Join(t.TempDir(), "Show - 05.mkv")
	if err := os.WriteFile(path, make([]byte, 1024), 0o644); err != nil {
		t.Fatal(err)
	}
	if _, err := p.store.SaveLocalFiles(t.Context(), 77, []store.LocalFile{{Path: path, Size: 1024, AnimeID: 10, Episode: 5, Season: 1, Confidence: 1}}); err != nil {
		t.Fatal(err)
	}
	p.torrent = torrent.NewClient("http://127.0.0.1:1")
	req := PlayRequest{AnimeID: 10, Episode: 5, Season: 1, AudioChosen: true, Prefs: score.DefaultPreferences()}
	req.Prefs.Audio = "dub"
	for _, c := range []struct {
		languages []string
		plays     bool
	}{{[]string{"jpn", "eng"}, true}, {[]string{"jpn"}, false}, {[]string{""}, true}} {
		info := &transcode.MediaInfo{Duration: 1400}
		for _, l := range c.languages {
			info.Audio = append(info.Audio, transcode.Stream{Language: l})
		}
		p.WithProber(fakeProber{info: info})
		if _, ok, err := p.startLocal(t.Context(), req); ok != c.plays || err != nil {
			t.Errorf("a file with %q as sound plays as a dub: %v, %v, want %v", c.languages, ok, err, c.plays)
		}
	}
}

func TestPlayUsesATenBitReleaseOnceTheNormalOnesAreDead(t *testing.T) {
	quickRace(t)
	const hi10 = "[Old] Sousou no Frieren - 01 [1080p Hi10P].mkv"
	small := "[Live] Sousou no Frieren - 01 [720p].mkv"
	for name, c := range map[string]struct {
		found []indexer.Torrent
		dead  []string
		want  string
	}{
		"a normal release delivers": {[]indexer.Torrent{release(goodHash, small, 50), release(otherHash, hi10, 900)}, nil, goodHash},
		"every normal one is dead":  {[]indexer.Torrent{release(deadHash, small, 50), release(otherHash, hi10, 40)}, []string{deadHash}, otherHash},
		"all of them are dead":      {[]indexer.Torrent{release(deadHash, small, 50), release(otherHash, hi10, 40)}, []string{deadHash, otherHash}, ""},
	} {
		engine := newFakeEngine(c.dead...)
		p := newPlayback(t, engine, c.found)
		got, _, _, _, _, err := p.attach(context.Background(), askFor(1))
		if got.Torrent.InfoHash != c.want || (err == nil) != (c.want != "") {
			t.Errorf("%s: attach = %q, %v; want %q", name, got.Torrent.InfoHash, err, c.want)
		}
		if name == "a normal release delivers" && wasAdded(engine, otherHash) {
			t.Error("the 10-bit release was tried beside a normal one that works")
		}
	}
}

func TestATenBitReleaseWaitsForASharperNormalOne(t *testing.T) {
	quickRace(t)
	var found []indexer.Torrent
	var dead []string
	for i, hash := range []string{"a", "b", "c", "d", "e"} {
		found = append(found, release(strings.Repeat(hash, 40), "[Group"+strings.ToUpper(hash)+"] Sousou no Frieren - 01 [1080p].mkv", 900-100*i))
		dead = append(dead, strings.Repeat(hash, 40))
	}
	found = append(found, release(otherHash, "[Old] Sousou no Frieren - 01 [480p Hi10P].mkv", 40))
	engine := newFakeEngine(dead...)
	p := newPlayback(t, engine, found)
	if got, _, _, _, _, err := p.attach(context.Background(), askFor(1)); err == nil {
		t.Errorf("attach took %s while a 1080p release was still untried", got.Torrent.Title)
	}
	if wasAdded(engine, otherHash) {
		t.Error("the 480p release was tried before every 1080p one")
	}
}
