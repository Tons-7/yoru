package library

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"yoru/internal/anilist"
	"yoru/internal/indexer"
	"yoru/internal/metadata"
	"yoru/internal/player"
	"yoru/internal/score"
	"yoru/internal/store"
	"yoru/internal/transcode"
)

func at(position, duration float64) player.Event {
	return player.Event{Kind: player.EventPosition, Position: position, Duration: duration}
}

func playing(events ...player.Event) *fakePlayer {
	pl := &fakePlayer{events: make(chan player.Event, len(events))}
	for _, e := range events {
		pl.events <- e
	}
	close(pl.events)
	return pl
}

func desktopPlayback(t *testing.T) (*Playback, *recordingPlayer) {
	t.Helper()
	ctx := t.Context()
	st := prefetchStore(t)
	if _, err := st.ImportList(ctx, []store.Anime{
		{ID: 9, Romaji: "Show", Synonyms: "[]", Genres: "[]", Episodes: new(12)},
		{ID: 10, Romaji: "Other", Synonyms: "[]", Genres: "[]", Episodes: new(12)},
		{ID: 11, Romaji: "Film", Format: new("MOVIE"), Synonyms: "[]", Genres: "[]", Episodes: new(1)},
	}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	dir := t.TempDir()
	for id, episodes := range map[int]int{9: 6, 10: 1, 11: 1} {
		var files []store.LocalFile
		for ep := 1; ep <= episodes; ep++ {
			path := filepath.Join(dir, fmt.Sprintf("%d - %02d.mkv", id, ep))
			if err := os.WriteFile(path, make([]byte, 1024), 0o644); err != nil {
				t.Fatal(err)
			}
			files = append(files, store.LocalFile{Path: path, Size: 1024, AnimeID: id, Episode: ep, Season: 1, Confidence: 1})
		}
		if _, err := st.SaveLocalFiles(ctx, int64(id), files); err != nil {
			t.Fatal(err)
		}
	}
	st.SetSetting(ctx, "playback.autonext", "true")
	mpv := &recordingPlayer{fakePlayer: fakePlayer{events: make(chan player.Event)}}
	return NewPlayback(st, nil, nil, mpv, t.TempDir(), discard()).
		WithSync(NewSync(st, anilist.New(discard()), discard())), mpv
}

func byHand(id, episode int) PlayRequest {
	return PlayRequest{AnimeID: id, Episode: episode, Season: 1, External: true, Prefs: score.DefaultPreferences()}
}

type watchedPlayer struct {
	*recordingPlayer
	opening func()
}

func (w *watchedPlayer) Play(ctx context.Context, o player.Options) error {
	w.opening()
	return w.recordingPlayer.Play(ctx, o)
}

func TestThePageKnowsTheNextEpisodeIsOnItsWay(t *testing.T) {
	p, mpv := desktopPlayback(t)
	var next, running bool
	p.player = &watchedPlayer{mpv, func() {
		next = p.ExternalNext()
		running, _ = p.ExternalOpen()
	}}
	p.advance(9, 1, 1)
	if len(mpv.played()) != 1 || !next || running {
		t.Fatalf("%d plays, next %v, running %v while episode 2 was opening", len(mpv.played()), next, running)
	}
	if running, _ = p.ExternalOpen(); !running || p.ExternalNext() {
		t.Fatalf("running %v, next %v once episode 2 plays", running, p.ExternalNext())
	}
}

func TestLookingAtAWatchedEpisodeDoesNotCountIt(t *testing.T) {
	ctx := t.Context()
	p, _ := desktopPlayback(t)
	for range 7 {
		if _, err := p.store.SavePlayback(ctx, store.PlaybackState{AnimeID: 9, EpKey: "5", Position: 1390, Duration: 1400, Played: 120}); err != nil {
			t.Fatal(err)
		}
	}
	p.track(playing(at(60, 1400), player.Event{Kind: player.EventExit}), desktopRun{animeID: 9, episode: 5})
	if progress, _ := p.store.ListProgress(ctx); progress[9] != 0 {
		t.Fatalf("progress = %d after a look at an episode watched long ago", progress[9])
	}
	p.track(playing(at(1395, 1400), player.Event{Kind: player.EventExit}), desktopRun{animeID: 9, episode: 5})
	if progress, _ := p.store.ListProgress(ctx); progress[9] != 5 {
		t.Fatalf("progress = %d after watching it to the end again, want 5", progress[9])
	}
}

func TestALostStreamIsNotTheEndOfTheEpisode(t *testing.T) {
	end := player.Event{Kind: player.EventEnd, Reason: "eof"}
	skipped := player.Event{Kind: player.EventEnd, Reason: "eof", Position: 1395}
	for name, c := range map[string]struct {
		events []player.Event
		ending float64
		ended  bool
	}{
		"lost half way":               {[]player.Event{at(700, 1400), end}, 0, false},
		"lost with an error":          {[]player.Event{at(700, 1400), {Kind: player.EventEnd, Reason: "error"}}, 0, false},
		"near the end":                {[]player.Event{at(1380, 1400), end}, 0, true},
		"skipped to the end":          {[]player.Event{at(1200, 1400), skipped}, 0, true},
		"after the ending has begun":  {[]player.Event{at(1210, 1400), end}, 1200, true},
		"an ending marked at the top": {[]player.Event{at(210, 1400), end}, 5, false},
	} {
		p, mpv := desktopPlayback(t)
		p.track(playing(c.events...), desktopRun{animeID: 9, episode: 1, season: 1, ending: c.ending})
		_, _, failed := p.External()
		at, _ := p.store.ResumeAt(t.Context(), 9, "1")
		if ended := len(mpv.played()) == 1; ended != c.ended {
			t.Errorf("%s: next episode started %v, want %v", name, ended, c.ended)
		}
		if c.ended != (failed == "") {
			t.Errorf("%s: said %q", name, failed)
		}
		if !c.ended && at != c.events[0].Position {
			t.Errorf("%s: resumes at %v, want where it stopped", name, at)
		}
	}
}

func TestThePageHearsThatThePlayerCouldNotOpen(t *testing.T) {
	for _, kind := range []player.EventKind{player.EventEnd, player.EventExit} {
		p, mpv := desktopPlayback(t)
		p.track(playing(player.Event{Kind: kind, Reason: "error"}), desktopRun{animeID: 9, episode: 1, name: "VLC"})
		if _, _, failed := p.External(); !strings.HasPrefix(failed, "VLC couldn't open the episode.") || len(mpv.played()) != 0 {
			t.Errorf("%v: said %q, plays %d", kind, failed, len(mpv.played()))
		}
	}
}

type failingProber struct{ err error }

func (f failingProber) Probe(context.Context, string) (*transcode.MediaInfo, error) {
	return nil, f.err
}

func TestAFileThatIsNoVideoIsNotHandedToThePlayer(t *testing.T) {
	p, mpv := desktopPlayback(t)
	p.WithProber(failingProber{fmt.Errorf("ffprobe: %w", transcode.ErrNotVideo)})
	if _, err := p.Start(t.Context(), byHand(9, 1)); err == nil || !strings.Contains(err.Error(), "isn't a video") || len(mpv.played()) != 0 {
		t.Errorf("answered %v and started %d players, want a refusal and none", err, len(mpv.played()))
	}
	p.WithProber(failingProber{transcode.ErrProbeTimeout})
	if _, err := p.Start(t.Context(), byHand(9, 1)); err != nil || len(mpv.played()) != 1 {
		t.Errorf("a slow start answered %v and started %d players, want one", err, len(mpv.played()))
	}
}

type heldProber struct {
	hold    string
	reached chan struct{}
	release chan struct{}
}

func (h heldProber) Probe(ctx context.Context, source string) (*transcode.MediaInfo, error) {
	if strings.Contains(source, h.hold) {
		close(h.reached)
		select {
		case <-ctx.Done():
			return nil, ctx.Err()
		case <-h.release:
		}
	}
	return &transcode.MediaInfo{Duration: 1400}, nil
}

func TestTheNextEpisodeGivesWayToWhatYouStart(t *testing.T) {
	for name, c := range map[string]struct {
		meanwhile func(*Playback)
		plays     []string
	}{
		"another show":       {func(p *Playback) { p.Start(context.Background(), byHand(10, 1)) }, []string{"Other · Episode 1"}},
		"the same episode":   {func(p *Playback) { p.Start(context.Background(), byHand(9, 1)) }, []string{"Show · Episode 1"}},
		"Stop":               {func(p *Playback) { p.StopPlayers() }, nil},
		"a phone's playback": {func(p *Playback) { p.Start(context.Background(), PlayRequest{AnimeID: 10, Episode: 1}) }, []string{"Show · Episode 2"}},
	} {
		p, mpv := desktopPlayback(t)
		h := heldProber{hold: "9 - 02", reached: make(chan struct{}), release: make(chan struct{})}
		p.WithProber(h)
		done := make(chan struct{})
		go func() { p.advance(9, 1, 1); close(done) }()
		<-h.reached
		c.meanwhile(p)
		close(h.release)
		<-done
		var titles []string
		for _, o := range mpv.played() {
			titles = append(titles, o.Title)
		}
		if !slices.Equal(titles, c.plays) {
			t.Errorf("%s: opened %q, want %q", name, titles, c.plays)
		}
		if _, _, failed := p.External(); failed != "" {
			t.Errorf("%s: said %q", name, failed)
		}
	}
}

func TestAnOldNextEpisodeStopsNothing(t *testing.T) {
	p, mpv := desktopPlayback(t)
	p.trackGen.Store(5)
	req := byHand(9, 2)
	req.auto, req.after = true, 4
	if _, err := p.Start(t.Context(), req); !errors.Is(err, errTakenOver) || len(mpv.played()) != 0 {
		t.Fatalf("err %v, %d plays; want it to give up", err, len(mpv.played()))
	}
	defer p.turn.takeOver()()
	p.advance(9, 1, 1)
	if len(mpv.played()) != 0 {
		t.Error("the next episode opened while one started by hand was on its way")
	}
}

func TestDesktopPlayersAskIfStillWatching(t *testing.T) {
	ctx := t.Context()
	p, mpv := desktopPlayback(t)
	p.store.SetSetting(ctx, "playback.still_watching", "2")
	for ep := 1; ep <= 3; ep++ {
		p.advance(9, ep, 1)
	}
	_, asking := p.ExternalOpen()
	if len(mpv.played()) != 2 || asking == nil || *asking != (StillWatching{AnimeID: 9, Episode: 4, Title: "Show"}) {
		t.Fatalf("%d episodes by themselves, asking %+v; want 2, then the question for episode 4", len(mpv.played()), asking)
	}
	if _, err := p.Start(ctx, byHand(9, 4)); err != nil {
		t.Fatal(err)
	}
	if running, asking := p.ExternalOpen(); asking != nil || !running {
		t.Fatalf("running %v, asking %+v after Play next", running, asking)
	}
	p.advance(9, 4, 1)
	if len(mpv.played()) != 4 {
		t.Fatalf("%d plays, want episode 5 to follow the one started by hand", len(mpv.played()))
	}

	for name, c := range map[string]struct {
		events []player.Event
		want   int
	}{
		"mpv's first word on the pause": {[]player.Event{{Kind: player.EventPause}, at(1, 1400), at(2, 1400)}, 7},
		"a pause":                       {[]player.Event{{Kind: player.EventPause, Paused: true}}, 0},
		"a jump":                        {[]player.Event{at(1, 1400), at(600, 1400)}, 0},
		"an automatic skip":             {[]player.Event{at(100, 1400), at(190, 1400)}, 7},
	} {
		p.turn.alone = 7
		run := desktopRun{animeID: 9, episode: 1, gen: p.trackGen.Load(), auto: player.AutoSkip{Opening: true},
			skips: []player.SkipRange{{Kind: "op", Start: 100, End: 190}}}
		p.track(playing(append(c.events, player.Event{Kind: player.EventExit})...), run)
		if p.turn.alone != c.want {
			t.Errorf("%s: count %d, want %d", name, p.turn.alone, c.want)
		}
	}
}

type onAsking struct {
	slog.Handler
	do func()
}

func (h onAsking) Handle(ctx context.Context, r slog.Record) error {
	if strings.HasPrefix(r.Message, "no sign of anyone") {
		h.do()
	}
	return h.Handler.Handle(ctx, r)
}

func TestThePageHearsWhyTheNextEpisodeWaits(t *testing.T) {
	ctx := t.Context()
	said := func(p *Playback) string {
		_, _, failed := p.External()
		return failed
	}
	waiting := func(t *testing.T) *Playback {
		p, _ := desktopPlayback(t)
		p.store.SetSetting(ctx, "playback.still_watching", "2")
		p.advance(9, 1, 1)
		p.advance(9, 2, 1)
		if text := said(p); text != "" {
			t.Fatalf("said %q while episodes still follow", text)
		}
		return p
	}

	p := waiting(t)
	p.advance(9, 3, 1)
	if text, want := said(p), "Yoru stopped after 2 episodes untouched. Press Episode 4 in the episode list to go on."; text != want {
		t.Errorf("said %q, want %q", text, want)
	}
	if _, err := p.Start(ctx, byHand(9, 4)); err != nil {
		t.Fatal(err)
	}
	if text := said(p); text != "" {
		t.Errorf("still says %q once episode 4 plays", text)
	}

	for id, want := range map[int]string{10: "Open Other · Episode 1 to go on.", 11: "Open Film to go on."} {
		p := waiting(t)
		if ok, err := p.store.AddUpNext(ctx, id, 1); !ok || err != nil {
			t.Fatal(ok, err)
		}
		p.advance(9, 12, 1)
		if text := said(p); !strings.HasSuffix(text, " untouched. "+want) {
			t.Errorf("said %q, want it to end with %q", text, want)
		}
	}

	p = waiting(t)
	stopped := false
	p.log = slog.New(onAsking{p.log.Handler(), func() { stopped = true; p.StopPlayers() }})
	p.advance(9, 3, 1)
	if text := said(p); !stopped || text != "" {
		t.Errorf("stopped %v, said %q to someone who pressed Stop", stopped, text)
	}
}

func TestAFailedNextShowIsNamed(t *testing.T) {
	ctx := t.Context()
	p := newPlayback(t, newFakeEngine(), nil)
	p.player = &fakePlayer{}
	p.WithPrefetcher(NewPrefetcher(p.store, p.finder, p.torrent, discard()))
	if _, err := p.store.ImportList(ctx, []store.Anime{
		{ID: 20, Romaji: "Next Season", Synonyms: "[]", Genres: "[]", Episodes: new(12)},
		{ID: 21, Romaji: "The Film", Format: new("MOVIE"), Synonyms: "[]", Genres: "[]", Episodes: new(1)},
	}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	p.store.SetSetting(ctx, "playback.autonext", "true")
	for id, want := range map[int]string{20: "Next Season · Episode 1 didn't start: ", 21: "The Film didn't start: "} {
		if ok, err := p.store.AddUpNext(ctx, id, 1); !ok || err != nil {
			t.Fatal(ok, err)
		}
		p.advance(1, 28, 1)
		if _, _, failed := p.External(); !strings.HasPrefix(failed, want) {
			t.Errorf("said %q, want it to begin with %q", failed, want)
		}
		if err := p.store.RemoveUpNext(ctx, id, 1); err != nil {
			t.Fatal(err)
		}
	}
}

func TestAPausedPlayerKeepsNewerProgress(t *testing.T) {
	ctx := t.Context()
	p, _ := desktopPlayback(t)
	pl := &fakePlayer{events: make(chan player.Event)}
	done := make(chan struct{})
	go func() { p.track(pl, desktopRun{animeID: 9, episode: 1}); close(done) }()
	pl.events <- at(600, 1400)
	pl.events <- at(603, 1400)
	pl.events <- player.Event{Kind: player.EventPause, Paused: true}
	pl.events <- at(603, 1400)
	if got, _ := p.store.ResumeAt(ctx, 9, "1"); got != 603 {
		t.Errorf("paused at 603, saved %v", got)
	}
	if _, err := p.store.SavePlayback(ctx, store.PlaybackState{AnimeID: 9, EpKey: "1", Position: 900, Duration: 1400, Played: 100}); err != nil {
		t.Fatal(err)
	}
	pl.events <- player.Event{Kind: player.EventExit, Position: 603, Duration: 1400}
	<-done
	if got, _ := p.store.ResumeAt(ctx, 9, "1"); got != 900 {
		t.Errorf("closing the paused window put the place back to %v, want 900", got)
	}
}

func TestDesktopPlayersReadyTheNextEpisode(t *testing.T) {
	for name, c := range map[string]struct {
		position float64
		hash     string
		want     bool
	}{
		"near the end":             {1300, "", true},
		"with much to go":          {300, "", false},
		"while it still downloads": {1300, otherHash, false},
	} {
		engine := newFakeEngine()
		p := newPlayback(t, engine, []indexer.Torrent{release(goodHash, "[Best] Sousou no Frieren - 02 [1080p].mkv", 900)})
		p.WithPrefetcher(NewPrefetcher(p.store, p.finder, p.torrent, discard()))
		run := desktopRun{animeID: 1, episode: 1, hash: c.hash}
		if !c.want {
			if p.readyAhead(run, c.position, 1400) {
				t.Errorf("%s: the next episode was readied", name)
			}
			continue
		}
		p.track(playing(at(c.position, 1400), player.Event{Kind: player.EventExit}), run)
		eventually(t, "the next episode to be loaded", func() bool {
			engine.mu.Lock()
			defer engine.mu.Unlock()
			return len(engine.added) > 0
		})
	}
}

type skipPlayer struct {
	fakePlayer
	got []player.SkipRange
}

func (s *skipPlayer) SetSkipRanges(r []player.SkipRange) { s.got = r }

func TestSkipsFoundWhilePlayingReachThePlayer(t *testing.T) {
	ctx := t.Context()
	p, _ := desktopPlayback(t)
	var looked []string
	p.WithSkipFinder(func(animeID, episode int, parts []string) bool {
		looked = append(looked, fmt.Sprint(animeID, episode, parts))
		p.store.SaveOwnSkip(ctx, animeID, episode, player.SkipRange{Kind: "op", Start: 60, End: 150, Source: "found"})
		p.store.SaveOwnSkip(ctx, animeID, episode, player.SkipRange{Kind: "ed", Start: 1300, End: 1390, Source: "found"})
		return true
	})
	asked := make(chan struct{})
	run := desktopRun{animeID: 9, episode: 2, asked: asked, auto: player.AutoSkip{Opening: true}}
	pl := &skipPlayer{}
	p.lateSkips(pl, &run)
	if len(looked) != 0 {
		t.Fatal("the finder ran before AniSkip had answered")
	}
	close(asked)
	p.lateSkips(pl, &run)
	p.lateSkips(pl, &run)
	p.lateSkips(pl, &run)
	if !slices.Equal(looked, []string{"9 2 [op ed]"}) {
		t.Errorf("looked %q", looked)
	}
	if len(pl.got) != 1 || pl.got[0].Kind != "op" || run.ending != 1300 {
		t.Errorf("the player got %+v, ending %v; want only the opening, which is the one to skip", pl.got, run.ending)
	}
}

func TestASilentAniSkipDoesNotHoldThePlayer(t *testing.T) {
	st := skipStore(t)
	answer := make(chan struct{})
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		<-answer
		fmt.Fprint(w, `{"found":true,"results":[{"skipType":"op","skipId":"a","interval":{"startTime":10,"endTime":100}}]}`)
	}))
	t.Cleanup(srv.Close)
	meta := metadata.New()
	meta.SetURL("aniskip", srv.URL)
	was := SkipsWait
	SkipsWait = 50 * time.Millisecond
	t.Cleanup(func() { SkipsWait = was })
	p := NewPlayback(st, nil, nil, nil, t.TempDir(), discard()).WithEnricher(NewEnricher(st, meta, discard()))

	ctx, cancel := context.WithCancel(t.Context())
	prefs, _ := st.Prefs(ctx, 7)
	type answered struct {
		ranges []player.SkipRange
		asked  <-chan struct{}
	}
	got := make(chan answered, 1)
	go func() {
		ranges, _, asked := p.skipRanges(ctx, PlayRequest{AnimeID: 7, Episode: 1}, &transcode.MediaInfo{Duration: 1420}, prefs)
		got <- answered{ranges, asked}
	}()
	var a answered
	select {
	case a = <-got:
	case <-time.After(5 * time.Second):
		close(answer)
		t.Fatal("the player waited for AniSkip")
	}
	cancel()
	close(answer)
	<-a.asked
	if stored, _ := st.SkipRanges(t.Context(), 7, 1); len(a.ranges) != 0 || len(stored) != 1 {
		t.Errorf("at once %+v, saved behind %+v; want the late answer kept", a.ranges, stored)
	}
}

func TestWhatThePlayerIsGiven(t *testing.T) {
	ctx := t.Context()
	p, mpv := desktopPlayback(t)
	info := &transcode.MediaInfo{Duration: 1400,
		Audio: []transcode.Stream{{Language: "jpn"}},
		Subtitles: []transcode.Stream{
			{Language: "eng", Title: "Signs & Songs", Default: true}, {Language: "eng", Title: "Dialogue"},
		},
		Chapters: []transcode.Chapter{
			{Title: "Opening", Start: 0, End: 90, Kind: "op"}, {Title: "Part A", Start: 90, End: 1300},
			{Title: "Ending", Start: 1300, End: 1400, Kind: "ed"},
		}}
	p.WithProber(fakeProber{info: info})
	open := func(req PlayRequest) player.Options {
		t.Helper()
		if _, err := p.Start(ctx, req); err != nil {
			t.Fatal(err)
		}
		plays := mpv.played()
		return plays[len(plays)-1]
	}

	first := open(byHand(9, 1))
	if first.Title != "Show · Episode 1" || first.SubTrack != 2 || first.Follows || first.ChaptersFile != "" {
		t.Errorf("episode 1 opened with %+v", first)
	}
	if film := open(byHand(11, 1)); film.Title != "Film" {
		t.Errorf("a film is called %q", film.Title)
	}
	p.store.SaveOwnSkip(ctx, 9, 2, player.SkipRange{Kind: "op", Start: 5, End: 80, Source: "marked"})
	p.advance(9, 1, 1)
	plays := mpv.played()
	next := plays[len(plays)-1]
	if next.Title != "Show · Episode 2" || !next.Follows {
		t.Errorf("episode 2 opened with %+v", next)
	}
	if body, err := os.ReadFile(next.ChaptersFile); err != nil || !strings.Contains(string(body), "Part A") {
		t.Errorf("the file's own chapters are gone: %s, %v", body, err)
	}
}
