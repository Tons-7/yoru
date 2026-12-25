package library

import (
	"context"
	"errors"
	"slices"
	"testing"
	"time"

	"yoru/internal/indexer"
	"yoru/internal/player"
	"yoru/internal/score"
	"yoru/internal/store"
)

const packHash = "8888888888888888888888888888888888888888"

func withPack(t *testing.T, engine *fakeEngine, results ...indexer.Torrent) *Playback {
	t.Helper()
	p := newPlayback(t, engine, results)
	ctx := context.Background()
	if _, err := p.store.ImportList(ctx, []store.Anime{{ID: 2, Romaji: "Monster", Synonyms: "[]", Genres: "[]"}}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	engine.ids[60] = packHash
	for i, ep := range []string{"1", "2"} {
		if err := p.store.RecordTorrent(ctx, store.TorrentRecord{InfoHash: packHash, EngineID: 60, Name: "Monster pack",
			AnimeID: 2, EpKey: ep, FileIndex: i, FilePath: ep + ".mkv"}); err != nil {
			t.Fatal(err)
		}
	}
	return p
}

func pinnedFiles(t *testing.T, st *store.Store) []string {
	t.Helper()
	entries, err := st.CacheEntries(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	var out []string
	for _, e := range entries {
		if e.Pinned {
			out = append(out, e.InfoHash)
		}
	}
	return out
}

func playFrieren(p *Playback, external bool) error {
	_, err := p.Start(context.Background(), PlayRequest{AnimeID: 1, Episode: 1, Season: 1, External: external, Prefs: score.DefaultPreferences()})
	return err
}

func TestStartingAnEpisodeLeavesAPackSomeoneWatches(t *testing.T) {
	good := release(goodHash, "[Live] Sousou no Frieren - 01 [1080p].mkv", 50)

	engine := newFakeEngine()
	p := withPack(t, engine, good)
	if err := p.store.PinCache(context.Background(), packHash, 1, true); err != nil {
		t.Fatal(err)
	}
	if err := playFrieren(p, false); err != nil {
		t.Fatal(err)
	}
	if engine.isPaused(60) {
		t.Error("a pack was paused while one of its episodes plays")
	}

	engine = newFakeEngine()
	p = withPack(t, engine, good)
	p.EnterStage(2, 1, Stage{Step: "start"})
	if err := playFrieren(p, false); err != nil {
		t.Fatal(err)
	}
	if engine.isPaused(60) {
		t.Error("a pack was paused while another device opens one of its episodes")
	}
}

func TestDownloadsResumeWhileAFinishedEpisodePlays(t *testing.T) {
	engine := newFakeEngine()
	p := withPack(t, engine, release(goodHash, "[Live] Sousou no Frieren - 01 [1080p].mkv", 50))
	ctx := context.Background()
	const done = "7777777777777777777777777777777777777777"
	if err := p.store.RecordTorrent(ctx, store.TorrentRecord{InfoHash: done, EngineID: 61, Name: "Frieren - 02", AnimeID: 1, EpKey: "2"}); err != nil {
		t.Fatal(err)
	}
	if err := p.store.SetCacheBytes(ctx, done, 0, 100, true); err != nil {
		t.Fatal(err)
	}
	if err := p.store.PinCache(ctx, done, 0, true); err != nil {
		t.Fatal(err)
	}
	if err := playFrieren(p, false); err != nil {
		t.Fatal(err)
	}
	if !engine.isPaused(60) {
		t.Fatal("the background download was not paused for the start")
	}
	p.Suspend(ctx, 1, 1)
	if engine.isPaused(60) {
		t.Error("downloads stay paused for an episode that is already on disk")
	}
}

func TestAHeldEpisodeNeverOpenedGivesTheLineBack(t *testing.T) {
	old := unopenedResume
	unopenedResume = 50 * time.Millisecond
	t.Cleanup(func() { unopenedResume = old })
	engine := newFakeEngine()
	p := withPack(t, engine)
	engine.ids[62] = goodHash
	if err := p.store.RecordTorrent(context.Background(), store.TorrentRecord{InfoHash: goodHash, EngineID: 62,
		Name: "[Live] Sousou no Frieren - 01 [1080p]", AnimeID: 1, EpKey: "1", FilePath: "Frieren - 01.mkv"}); err != nil {
		t.Fatal(err)
	}
	if err := playFrieren(p, false); err != nil {
		t.Fatal(err)
	}
	eventually(t, "the paused download to run again", func() bool {
		engine.mu.Lock()
		defer engine.mu.Unlock()
		paused, touched := engine.paused[60]
		return touched && !paused
	})
}

type brokenPlayer struct{ fakePlayer }

func (brokenPlayer) Play(context.Context, player.Options) error { return errors.New("no window") }

func TestAPlayerThatDoesNotStartLeavesNothingMarkedPlaying(t *testing.T) {
	engine := newFakeEngine()
	p := withPack(t, engine, release(goodHash, "[Live] Sousou no Frieren - 01 [1080p].mkv", 50))
	p.player = &brokenPlayer{}
	if err := playFrieren(p, true); err == nil {
		t.Fatal("a player that failed to open read as started")
	}
	if pinned := pinnedFiles(t, p.store); len(pinned) != 0 {
		t.Errorf("%v still marked playing", pinned)
	}
	if engine.isPaused(60) {
		t.Error("the download paused for the start stayed paused")
	}

	if err := p.store.PinCache(context.Background(), goodHash, 0, true); err != nil {
		t.Fatal(err)
	}
	if err := playFrieren(p, true); err == nil {
		t.Fatal("a player that failed to open read as started")
	}
	if pinned := pinnedFiles(t, p.store); !slices.Contains(pinned, goodHash) {
		t.Error("an episode playing in a browser lost its mark when the desktop player failed")
	}
}

func TestThePlayerWindowKeepsTheReleaseABrowserPlays(t *testing.T) {
	watching := false
	p := withPack(t, newFakeEngine(), release(goodHash, "[Live] Sousou no Frieren - 01 [1080p].mkv", 50))
	p.WithStreams(func(animeID, episode int) bool { return watching && animeID == 1 && episode == 1 })
	p.player = &fakePlayer{events: make(chan player.Event)}
	ctx := context.Background()
	const friends = "6666666666666666666666666666666666666666"
	if err := p.store.RecordTorrent(ctx, store.TorrentRecord{InfoHash: friends, EngineID: 66, Name: "Frieren - 01", AnimeID: 1, EpKey: "1"}); err != nil {
		t.Fatal(err)
	}
	for _, watching = range []bool{true, false} {
		if err := p.store.PinCache(ctx, friends, 0, true); err != nil {
			t.Fatal(err)
		}
		if err := p.launch(ctx, PlayRequest{AnimeID: 1, Episode: 1, External: true}, &Session{InfoHash: goodHash}); err != nil {
			t.Fatal(err)
		}
		if got := slices.Contains(pinnedFiles(t, p.store), friends); got != watching {
			t.Errorf("a browser plays it: %v; its release kept: %v", watching, got)
		}
	}
}

type opensOnce struct {
	fakePlayer
	opened bool
}

func (o *opensOnce) Play(context.Context, player.Options) error {
	if o.opened {
		o.events <- player.Event{Kind: player.EventExit}
		return errors.New("no window")
	}
	o.opened = true
	return nil
}

func TestARestartThatFailsLeavesNothingMarkedPlaying(t *testing.T) {
	ctx := context.Background()
	inWindow := func(t *testing.T) *Playback {
		p := withPack(t, newFakeEngine(), release(goodHash, "[Live] Sousou no Frieren - 01 [1080p].mkv", 50))
		p.player = &opensOnce{fakePlayer: fakePlayer{events: make(chan player.Event)}}
		if err := playFrieren(p, true); err != nil {
			t.Fatal(err)
		}
		if pinned := pinnedFiles(t, p.store); !slices.Equal(pinned, []string{goodHash}) {
			t.Fatalf("marked playing: %v, want the episode in the window", pinned)
		}
		return p
	}
	closed := func(t *testing.T, p *Playback) {
		eventually(t, "the old window to be gone", func() bool {
			running, _ := p.ExternalOpen()
			return !running
		})
	}

	for name, again := range map[string]func(*Playback) error{
		"the same release": func(p *Playback) error { return playFrieren(p, true) },
		"a file on disk": func(p *Playback) error {
			return p.launch(ctx, PlayRequest{AnimeID: 1, Episode: 1, External: true}, &Session{LocalPath: "1.mkv"})
		},
	} {
		p := inWindow(t)
		if err := again(p); err == nil {
			t.Fatalf("%s: a player that failed to open read as started", name)
		}
		closed(t, p)
		if pinned := pinnedFiles(t, p.store); len(pinned) != 0 {
			t.Errorf("%s: %v still marked playing with no window left", name, pinned)
		}
	}

	p := inWindow(t)
	if err := p.store.PinCache(ctx, packHash, 0, true); err != nil {
		t.Fatal(err)
	}
	if err := p.launch(ctx, PlayRequest{AnimeID: 2, Episode: 1, External: true}, &Session{InfoHash: packHash}); err == nil {
		t.Fatal("a player that failed to open read as started")
	}
	closed(t, p)
	if pinned := pinnedFiles(t, p.store); !slices.Equal(pinned, []string{packHash}) {
		t.Errorf("marked playing: %v, want only the episode a browser plays", pinned)
	}
}

func TestTheDesktopPlayerLeavesAnEpisodeAPhoneStillWatches(t *testing.T) {
	ctx := context.Background()
	open := true
	leave := func(engine *fakeEngine) *Playback {
		p := withPack(t, engine)
		p.WithStreams(func(animeID, episode int) bool { return open && animeID == 2 && episode == 1 })
		if err := p.store.SetSetting(ctx, "cache.prefetch_full", "false"); err != nil {
			t.Fatal(err)
		}
		if err := p.store.PinPlaying(ctx, 2, "1", packHash, 0); err != nil {
			t.Fatal(err)
		}
		return p
	}

	engine := newFakeEngine()
	p := leave(engine)
	p.Suspend(ctx, 2, 1)
	if pinned := pinnedFiles(t, p.store); !slices.Contains(pinned, packHash) || engine.isPaused(60) {
		t.Errorf("the phone's episode: marked %v, paused %v", pinned, engine.isPaused(60))
	}
	open = false
	p.Suspend(ctx, 2, 1)
	if pinned := pinnedFiles(t, p.store); len(pinned) != 0 || !engine.isPaused(60) {
		t.Errorf("with nobody left: marked %v, paused %v", pinned, engine.isPaused(60))
	}

	for _, open = range []bool{true, false} {
		p = leave(newFakeEngine())
		p.trackGen.Store(2)
		p.trackEp.Store(1<<32 | 1)
		pl := &fakePlayer{events: make(chan player.Event, 1)}
		pl.events <- player.Event{Kind: player.EventExit}
		p.track(pl, desktopRun{animeID: 2, episode: 1, gen: 1})
		if marked := len(pinnedFiles(t, p.store)) > 0; marked != open {
			t.Errorf("another episode opened in the window, phone watching %v: still marked %v", open, marked)
		}
	}
}

func TestLeavingAnEpisodeUnmarksTheCopyThatWasReplaced(t *testing.T) {
	p := withPack(t, newFakeEngine())
	ctx := context.Background()
	for i, hash := range []string{deadHash, otherHash} {
		if err := p.store.RecordTorrent(ctx, store.TorrentRecord{InfoHash: hash, EngineID: 70 + i, Name: "Frieren - 01", AnimeID: 1, EpKey: "1"}); err != nil {
			t.Fatal(err)
		}
		if i == 0 {
			if err := p.store.PinPlaying(ctx, 1, "1", hash, 0); err != nil {
				t.Fatal(err)
			}
		}
	}
	if err := p.store.PinCache(ctx, packHash, 0, true); err != nil {
		t.Fatal(err)
	}
	if engines, err := p.store.EpisodeEngines(ctx, 1, "1"); err != nil || len(engines) != 2 {
		t.Errorf("engines %v, %v; want both copies, so a device on the old one keeps it", engines, err)
	}
	p.Suspend(ctx, 1, 1)
	if pinned := pinnedFiles(t, p.store); len(pinned) != 1 || pinned[0] != packHash {
		t.Errorf("marked playing: %v, want only the other show", pinned)
	}
}
