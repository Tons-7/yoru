package library

import (
	"errors"
	"fmt"
	"net/http/httptest"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"yoru/internal/anilist"
	"yoru/internal/indexer"
	"yoru/internal/player"
	"yoru/internal/score"
	"yoru/internal/store"
	"yoru/internal/torrent"
)

func (f *fakeEngine) filedAs(what string) bool {
	f.mu.Lock()
	defer f.mu.Unlock()
	return slices.Contains(f.filed, what)
}

func TestAPackEpisodeStandsDownWithTheQueue(t *testing.T) {
	engine := newFakeEngine()
	srv := httptest.NewServer(engine.handler())
	t.Cleanup(srv.Close)
	_, st := pausableQueue(t)
	ctx := t.Context()
	recordPack(t, st, otherHash, "2", "3")
	engine.ids[50] = otherHash
	p := NewPrefetcher(st, nil, torrent.NewClient(srv.URL), discard())

	p.standDown(ctx, 1, 2)
	if !engine.filedAs("50/2 exclude") {
		t.Fatalf("asked %v, want episode 2's file left out", engine.filed)
	}
	engine.filed = nil
	st.SetCacheBytes(ctx, otherHash, 3, 100, true)
	p.standDown(ctx, 1, 3)
	if len(engine.filed) != 0 {
		t.Fatalf("a finished episode was left out: %v", engine.filed)
	}
	st.PinCache(ctx, otherHash, 2, true)
	p.standDown(ctx, 1, 2)
	if len(engine.filed) != 0 {
		t.Fatalf("a pack that is playing was touched: %v", engine.filed)
	}
}

func TestOneEpisodeOfAPausedPackRunsAlone(t *testing.T) {
	engine := newFakeEngine()
	srv := httptest.NewServer(engine.handler())
	t.Cleanup(srv.Close)
	_, st := pausableQueue(t)
	ctx := t.Context()
	recordPack(t, st, otherHash, "2", "3", "4")
	st.SetCacheBytes(ctx, otherHash, 4, 100, true)
	engine.ids[50] = otherHash
	p := NewPrefetcher(st, nil, torrent.NewClient(srv.URL), discard())
	p.narrowPause(ctx, otherHash, 2)
	if len(engine.filed) != 0 {
		t.Fatalf("a pack nobody paused was touched: %v", engine.filed)
	}
	p.SetUserPaused(otherHash, true)
	p.narrowPause(ctx, otherHash, 2)
	if !engine.filedAs("50/3 exclude") || engine.filedAs("50/2 exclude") || engine.filedAs("50/4 exclude") {
		t.Fatalf("asked %v, want only the unfinished other episode left out", engine.filed)
	}
	if !p.pausedByUser(FileKey(otherHash, 3)) || p.pausedByUser(FileKey(otherHash, 2)) {
		t.Fatal("the pause did not move to the other episode alone")
	}
}

func TestPausingOneFileOfADownload(t *testing.T) {
	engine := newFakeEngine()
	srv := httptest.NewServer(engine.handler())
	t.Cleanup(srv.Close)
	_, st := pausableQueue(t)
	c := NewCache(st, torrent.NewClient(srv.URL), t.TempDir(), discard())
	if err := c.PauseFile(t.Context(), otherHash, 3, true); err == nil {
		t.Fatal("paused a file of a download the engine does not hold")
	}
	engine.ids[50] = otherHash
	for paused, want := range map[bool]string{true: "50/3 exclude", false: "50/3 include"} {
		if err := c.PauseFile(t.Context(), strings.ToUpper(otherHash), 3, paused); err != nil || !engine.filedAs(want) {
			t.Fatalf("paused %v: %v, asked %v", paused, err, engine.filed)
		}
	}
	if err := NewCache(st, nil, t.TempDir(), discard()).PauseFile(t.Context(), otherHash, 3, true); err == nil {
		t.Fatal("paused without an engine")
	}
}

func TestYieldedDownloadPausedByHandStaysPaused(t *testing.T) {
	engine := newFakeEngine()
	p := newPlayback(t, engine, []indexer.Torrent{release(goodHash, "[Live] Sousou no Frieren - 01 [1080p].mkv", 50)})
	p.WithPrefetcher(NewPrefetcher(p.store, p.finder, p.torrent, discard()))
	ctx := t.Context()
	p.store.ImportList(ctx, []store.Anime{{ID: 2, Romaji: "Monster", Synonyms: "[]", Genres: "[]"}}, nil, store.ImportMerge)
	for id, hash := range map[int]string{50: otherHash, 51: thirdHash} {
		engine.ids[id] = hash
		if err := p.store.RecordTorrent(ctx, store.TorrentRecord{InfoHash: hash, EngineID: id, Name: hash, AnimeID: 2, EpKey: fmt.Sprint(id)}); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := p.Start(ctx, PlayRequest{AnimeID: 1, Episode: 1, Season: 1, Prefs: score.DefaultPreferences()}); err != nil {
		t.Fatal(err)
	}
	if !engine.isPaused(50) || !engine.isPaused(51) {
		t.Fatal("background downloads kept running")
	}
	p.prefetch.SetUserPaused(otherHash, true)
	p.Suspend(ctx, 1, 1)
	if !engine.isPaused(50) {
		t.Error("a download paused by hand was resumed")
	}
	if engine.isPaused(51) {
		t.Error("the other download was not resumed")
	}
}

func TestReadyNextLeavesAHandPausedDownloadAlone(t *testing.T) {
	for _, key := range []string{goodHash, FileKey(goodHash, 0)} {
		engine := newFakeEngine()
		p := newPlayback(t, engine, nil)
		p.WithPrefetcher(NewPrefetcher(p.store, p.finder, p.torrent, discard()))
		engine.ids[7], engine.paused[7] = goodHash, true
		if err := p.store.RecordTorrent(t.Context(), store.TorrentRecord{InfoHash: goodHash, EngineID: 7,
			Name: "[Best] Sousou no Frieren - 02 [1080p].mkv", AnimeID: 1, EpKey: "2", TotalSize: 1 << 30}); err != nil {
			t.Fatal(err)
		}
		p.prefetch.SetUserPaused(key, true)
		if _, err := p.ReadyNext(t.Context(), 1, 1); !errors.Is(err, errNotReadied) || !engine.isPaused(7) {
			t.Fatalf("%s: err %v, still paused %v", key, err, engine.isPaused(7))
		}
	}
}

func TestASupersededReleaseOutsideTheCacheIsKept(t *testing.T) {
	engine := newFakeEngine()
	srv := httptest.NewServer(engine.handler())
	t.Cleanup(srv.Close)
	_, st := pausableQueue(t)
	ctx := t.Context()
	for id, hash := range map[int]string{50: otherHash, 51: thirdHash} {
		engine.ids[id] = hash
		if err := st.RecordTorrent(ctx, store.TorrentRecord{InfoHash: hash, EngineID: id, Name: hash, AnimeID: 1, EpKey: "2", FilePath: "2.mkv", TotalSize: 100}); err != nil {
			t.Fatal(err)
		}
	}
	st.SetCacheBytes(ctx, otherHash, 0, 100, true)
	st.SetCacheBytes(ctx, thirdHash, 0, 100, true)
	cacheDir := t.TempDir()
	tc := torrent.NewClient(srv.URL).WithCacheDir(cacheDir)
	old, _ := st.Superseded(ctx, 1, "2")
	if len(old) != 1 {
		t.Fatalf("superseded %v, want one release", old)
	}
	engine.folder = filepath.Join(t.TempDir(), "mine")
	dropSuperseded(ctx, st, tc, discard(), 1, "2", nil)
	if len(engine.deleted) != 0 {
		t.Fatalf("deleted %v from a folder that isn't Yoru's", engine.deleted)
	}
	engine.folder = filepath.Join(cacheDir, "held")
	dropSuperseded(ctx, st, tc, discard(), 1, "2", nil)
	if len(engine.deleted) != 1 || !strings.EqualFold(engine.deleted[0], old[0]) {
		t.Fatalf("deleted %v, want %v", engine.deleted, old)
	}
}

func TestMakingRoomSparesFilmsAndSpecials(t *testing.T) {
	c, st := newCache(t)
	ctx := t.Context()
	st.ImportList(ctx, []store.Anime{{ID: 1, Romaji: "Show", Synonyms: "[]", Genres: "[]"}}, nil, store.ImportMerge)
	for i, ep := range []string{"1", "S1"} {
		hash := []string{goodHash, otherHash}[i]
		if err := st.RecordTorrent(ctx, store.TorrentRecord{InfoHash: hash, EngineID: i + 1, Name: hash, AnimeID: 1, EpKey: ep, FilePath: hash, TotalSize: 3 << 30}); err != nil {
			t.Fatal(err)
		}
		st.SetCacheBytes(ctx, hash, 0, 3<<30, true)
		st.PinCache(ctx, hash, 0, false)
	}
	st.MarkWatched(ctx, 1, 1)
	st.SetSetting(ctx, "cache.budget_bytes", fmt.Sprint(6<<30))
	if c.MakeRoom(ctx, 5<<30, 1) {
		t.Fatal("made more room than the watched episode could give")
	}
	if entries, _ := st.CacheEntries(ctx); len(entries) != 2 {
		t.Fatalf("%d entries left after a refusal, want both", len(entries))
	}
	if !c.MakeRoom(ctx, 2<<30, 1) {
		t.Fatal("no room made from a watched episode")
	}
	entries, _ := st.CacheEntries(ctx)
	if len(entries) != 1 || entries[0].EpKey != "S1" {
		t.Fatalf("left %+v, want the special", entries)
	}
}

func TestAutoNextStaysOffAndCrossesShowsWithoutTheirSeason(t *testing.T) {
	ctx := t.Context()
	st := prefetchStore(t)
	one, two := 1, 12
	st.ImportList(ctx, []store.Anime{{ID: 9, Romaji: "Show", Synonyms: "[]", Genres: "[]", Episodes: &one},
		{ID: 10, Romaji: "Next", Synonyms: "[]", Genres: "[]", Episodes: &two}}, nil, store.ImportMerge)
	dir := t.TempDir()
	path := filepath.Join(dir, "Next - 01.mkv")
	os.WriteFile(path, make([]byte, 1024), 0o644)
	if _, err := st.SaveLocalFiles(ctx, 10, []store.LocalFile{{Path: path, Size: 1024, AnimeID: 10, Episode: 1, Season: 1, Confidence: 1}}); err != nil {
		t.Fatal(err)
	}
	if ok, err := st.AddUpNext(ctx, 10, 1); !ok || err != nil {
		t.Fatal(ok, err)
	}
	mpv := &recordingPlayer{fakePlayer: fakePlayer{events: make(chan player.Event)}}
	p := NewPlayback(st, nil, nil, mpv, dir, discard()).WithSync(NewSync(st, anilist.New(discard()), discard()))

	p.advance(9, 1, 3)
	if n := len(mpv.played()); n != 0 {
		t.Fatalf("%d plays with Auto next off", n)
	}
	st.SetSetting(ctx, "playback.autonext", "true")
	p.advance(9, 1, 3)
	if n := len(mpv.played()); n != 1 {
		t.Fatalf("%d plays with Auto next on, want the next show's episode", n)
	}
	anime, episode, failed := p.External()
	if anime != 10 || episode != 1 || failed != "" {
		t.Fatalf("now playing %d:%d %q", anime, episode, failed)
	}
}

func TestAutoNextSearchesTheRightSeason(t *testing.T) {
	for name, c := range map[string]struct {
		follows bool
		release string
	}{
		"another show": {true, "[Group] Next S1 - 01 [1080p].mkv"},
		"the same one": {false, "[Group] Show S3 - 02 [1080p].mkv"},
	} {
		t.Run(name, func(t *testing.T) {
			ctx := t.Context()
			engine := newFakeEngine()
			srv := httptest.NewServer(engine.handler())
			t.Cleanup(srv.Close)
			st := prefetchStore(t)
			episodes := 12
			if c.follows {
				episodes = 1
			}
			twelve := 12
			if _, err := st.ImportList(ctx, []store.Anime{{ID: 9, Romaji: "Show", Synonyms: "[]", Genres: "[]", Episodes: &episodes},
				{ID: 10, Romaji: "Next", Synonyms: "[]", Genres: "[]", Episodes: &twelve}}, nil, store.ImportMerge); err != nil {
				t.Fatal(err)
			}
			if c.follows {
				if ok, err := st.AddUpNext(ctx, 10, 1); !ok || err != nil {
					t.Fatal(ok, err)
				}
			}
			if err := st.SetSetting(ctx, "playback.autonext", "true"); err != nil {
				t.Fatal(err)
			}
			mpv := &recordingPlayer{fakePlayer: fakePlayer{events: make(chan player.Event)}}
			finder := NewFinder(st, fixedIndexer{results: []indexer.Torrent{release(goodHash, c.release, 50)}}, discard())
			p := NewPlayback(st, finder, torrent.NewClient(srv.URL), mpv, t.TempDir(), discard()).WithSync(NewSync(st, anilist.New(discard()), discard()))
			p.advance(9, 1, 3)
			if n := len(mpv.played()); n != 1 {
				_, _, failed := p.External()
				t.Errorf("%d plays of %q, want one: %q", n, c.release, failed)
			}
		})
	}
}

func TestAChosenAudioPassesOverALocalFileWithTheOther(t *testing.T) {
	req := func(chosen bool, audio string) PlayRequest {
		r := PlayRequest{AudioChosen: chosen, Prefs: score.DefaultPreferences()}
		r.Prefs.Audio = audio
		return r
	}
	const dub, sub = "[Group] Show - 01 [1080p][English Dub].mkv", "[Group] Show - 01 [1080p].mkv"
	if !req(true, "sub").otherAudio(dub) {
		t.Error("sub was chosen and the dub file would play")
	}
	if req(false, "sub").otherAudio(dub) {
		t.Error("with no choice made for this play, the local file should play")
	}
	if req(true, "dub").otherAudio(dub) || req(true, "sub").otherAudio(sub) {
		t.Error("a file with the chosen audio was passed over")
	}
	if req(true, "sub").otherAudio("recording.ts") {
		t.Error("a raw recording was passed over for its format")
	}
}

func TestNoLatinTitleSaysSo(t *testing.T) {
	st := prefetchStore(t)
	ctx := t.Context()
	st.ImportList(ctx, []store.Anime{{ID: 1, Romaji: "葬送のフリーレン", Synonyms: "[]", Genres: "[]"}}, nil, store.ImportMerge)
	f := NewFinder(st, fixedIndexer{}, discard())
	if _, err := f.Find(ctx, Request{AnimeID: 1, Episode: 1, Prefs: score.DefaultPreferences()}); !errors.Is(err, ErrNoSearchTitle) {
		t.Fatalf("err = %v, want a reason", err)
	}
	if terms := searchTerms([]string{"葬送のフリーレン"}, "Frieren", 1, 0, 0, nil, false); len(terms) == 0 || !strings.Contains(terms[0], "Frieren") {
		t.Fatalf("terms %v, want the English title used", terms)
	}
}
