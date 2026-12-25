package library

import (
	"context"
	"errors"
	"fmt"
	"math"
	"strconv"
	"strings"
	"sync"
	"time"

	"yoru/internal/player"
	"yoru/internal/store"
	"yoru/internal/transcode"
)

var errTakenOver = errors.New("something else was started meanwhile")

type desktopRun struct {
	animeID, episode, season int
	gen                      uint64
	ending                   float64

	name     string
	hash     string
	file     int
	startAt  float64
	chapters []player.SkipRange
	skips    []player.SkipRange
	auto     player.AutoSkip
	length   int
	prefs    store.Prefs
	asked    <-chan struct{}

	byDefault bool
}

type StillWatching struct {
	AnimeID int    `json:"animeId"`
	Episode int    `json:"episode"`
	Title   string `json:"title"`
}

type desktopTurn struct {
	launching sync.Mutex
	tracks    sync.WaitGroup

	mu      sync.Mutex
	pending *context.CancelFunc
	byHand  int
	alone   int
	asking  *StillWatching
	running uint64
	shown   *openedEpisode
}

type openedEpisode struct {
	session Session
	audio   string
	done    chan struct{}
}

func (p *Playback) ClosePlayers(wait time.Duration) {
	p.StopPlayers()
	saved := make(chan struct{})
	go func() {
		p.turn.tracks.Wait()
		close(saved)
	}()
	select {
	case <-saved:
	case <-time.After(wait):
	}
}

func (t *desktopTurn) takeOver() func() {
	t.mu.Lock()
	defer t.mu.Unlock()
	t.byHand++
	t.alone, t.asking = 0, nil
	t.drop()
	return func() {
		t.mu.Lock()
		t.byHand--
		t.mu.Unlock()
	}
}

func (t *desktopTurn) stop() {
	t.mu.Lock()
	defer t.mu.Unlock()
	t.alone, t.asking = 0, nil
	t.drop()
}

func (t *desktopTurn) drop() {
	if t.pending != nil {
		(*t.pending)()
		t.pending = nil
	}
}

func (t *desktopTurn) wait(cancel context.CancelFunc) (free bool, done func()) {
	t.mu.Lock()
	defer t.mu.Unlock()
	if t.byHand > 0 {
		return false, func() {}
	}
	mine := &cancel
	t.pending = mine
	return true, func() {
		t.mu.Lock()
		defer t.mu.Unlock()
		if t.pending == mine {
			t.pending = nil
		}
	}
}

func (t *desktopTurn) stillThere() {
	t.mu.Lock()
	t.alone = 0
	t.mu.Unlock()
}

func (t *desktopTurn) goOn(limit int, next StillWatching) bool {
	t.mu.Lock()
	defer t.mu.Unlock()
	if limit > 0 && t.alone >= limit {
		t.asking = &next
		return false
	}
	t.alone++
	return true
}

func (t *desktopTurn) opened(gen uint64, shown *openedEpisode) {
	t.mu.Lock()
	t.running, t.shown = gen, shown
	t.mu.Unlock()
}

func (t *desktopTurn) closed(gen uint64) {
	t.mu.Lock()
	if t.running == gen {
		t.running = 0
	}
	t.mu.Unlock()
}

func (p *Playback) ExternalOpen() (running bool, asking *StillWatching) {
	p.turn.mu.Lock()
	defer p.turn.mu.Unlock()
	return p.turn.running != 0, p.turn.asking
}

func (p *Playback) ExternalNext() bool {
	p.turn.mu.Lock()
	defer p.turn.mu.Unlock()
	return p.turn.pending != nil
}

func (p *Playback) ExternalShown() bool {
	animeID, episode, _ := p.External()
	p.turn.mu.Lock()
	defer p.turn.mu.Unlock()
	shown := p.turn.shown
	return shown != nil && shown.session.AnimeID == animeID && shown.session.Episode == episode
}

func (p *Playback) alreadyOpen(ctx context.Context, req PlayRequest) *Session {
	if req.Arrival == "" {
		return nil
	}
	p.turn.mu.Lock()
	shown, running := p.turn.shown, p.turn.running != 0
	p.turn.mu.Unlock()
	if shown == nil || shown.session.AnimeID != req.AnimeID {
		return nil
	}
	session := shown.session
	same := session.Episode == req.Episode
	if req.Arrival == ArrivalMoved {
		if same || running {
			return &session
		}
		return nil
	}

	name, pl := p.external(ctx)
	if !running || name != session.Player || !stillRunning(pl) {
		return nil
	}
	if same && shown.audio == req.Prefs.Audio && (req.InfoHash == "" || strings.EqualFold(req.InfoHash, session.InfoHash)) ||
		!same && req.Arrival == ArrivalBack {
		p.turn.stillThere()
		return &session
	}
	return nil
}

func stillRunning(pl Player) bool {
	r, ok := pl.(interface{ Running() bool })
	return !ok || r.Running()
}

const windowCloses = 5 * time.Second

func (p *Playback) GiveWayToBrowser(ctx context.Context) {
	p.turn.mu.Lock()
	shown, open := p.turn.shown, p.turn.running != 0 || p.turn.pending != nil
	p.turn.mu.Unlock()
	if shown == nil || !open {
		return
	}
	p.log.Info("the browser plays now, closing the player window", "anime", shown.session.AnimeID, "episode", shown.session.Episode)
	p.StopPlayers()
	select {
	case <-shown.done:
	case <-ctx.Done():
	case <-time.After(windowCloses):
	}
}

func (p *Playback) say(text string) { p.advanceErr.Store(&text) }

func (p *Playback) onePart(ctx context.Context, animeID int) bool {
	total, _ := p.store.EpisodeCount(ctx, animeID)
	return total == 1
}

func (p *Playback) shownAs(ctx context.Context, animeID, episode int) string {
	title := p.store.ShownTitle(ctx, animeID)
	if title == "" || p.onePart(ctx, animeID) {
		return title
	}
	return fmt.Sprintf("%s · Episode %d", title, episode)
}

func stillLimit(prefs store.Prefs) int {
	n, _ := strconv.Atoi(prefs.String("playback.still_watching"))
	return n
}

func (p *Playback) probe(ctx context.Context, animeID int, source string) (*transcode.MediaInfo, error) {
	if p.prober == nil || source == "" {
		return nil, nil
	}
	ctx, cancel := context.WithTimeout(ctx, probeDeadline)
	defer cancel()
	info, err := p.prober.Probe(ctx, source)
	if errors.Is(err, transcode.ErrNotVideo) {
		p.log.Warn("not handed to the player", "anime", animeID, "err", err)
		return nil, errors.New("This file isn't a video. Choose another release.")
	}
	if err != nil {
		p.log.Debug("probe for the player", "anime", animeID, "err", err)
		return nil, nil
	}
	return info, nil
}

func subtitleTrack(info *transcode.MediaInfo, req PlayRequest, prefs store.Prefs) int {
	if info == nil {
		return 0
	}
	spoken := ""
	if i := transcode.ChooseAudio(info, req.Prefs.Audio); i < len(info.Audio) {
		spoken = info.Audio[i].Language
	}
	return player.ChooseSubtitle(info.Subtitles, req.Prefs.SubLanguages, spoken, prefs.String("subtitle.with_dub"))
}

func missingSkips(ranges []player.SkipRange) (parts []string) {
	for _, part := range []string{"op", "ed"} {
		if !player.HasPart(ranges, part) {
			parts = append(parts, part)
		}
	}
	return parts
}

func (p *Playback) knownSkips(ctx context.Context, animeID, episode, duration int, chapters []player.SkipRange) []player.SkipRange {
	own, _ := p.store.OwnSkips(ctx, animeID, episode)
	marked, found, elsewhere := player.ForLength(own, float64(duration))
	stored, _ := p.store.SkipRanges(ctx, animeID, episode)
	return player.Merge(marked, chapters, stored, found, elsewhere)
}

func (p *Playback) askSkips(ctx context.Context, animeID, episode, duration int, chapters []player.SkipRange, prefs store.Prefs) <-chan struct{} {
	asked := make(chan struct{})
	own, _ := p.store.OwnSkips(ctx, animeID, episode)
	marked, _, _ := player.ForLength(own, float64(duration))
	stored, _ := p.store.SkipRanges(ctx, animeID, episode)
	if p.enricher == nil || !SkipsWanted(player.Merge(marked, chapters), stored, prefs) {
		close(asked)
		return asked
	}
	go func() {
		defer close(asked)
		ctx, cancel := context.WithTimeout(context.WithoutCancel(ctx), time.Minute)
		defer cancel()
		if err := p.enricher.Skips(ctx, animeID, episode, duration); err != nil {
			p.log.Warn("fetch skip times", "anime", animeID, "err", err)
		}
	}()
	if SkipsWanted(p.knownSkips(ctx, animeID, episode, duration, chapters), nil, prefs) {
		select {
		case <-asked:
		case <-time.After(SkipsWait):
		case <-ctx.Done():
		}
	}
	return asked
}

func (p *Playback) WithSkipFinder(find func(animeID, episode int, parts []string) bool) *Playback {
	p.findSkips = find
	return p
}

func (p *Playback) lateSkips(pl Player, run *desktopRun) {
	if run.asked == nil || !SkipsWanted(run.skips, nil, run.prefs) {
		return
	}
	select {
	case <-run.asked:
	default:
		return
	}
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	ranges := p.knownSkips(ctx, run.animeID, run.episode, run.length, run.chapters)

	if missing := missingSkips(ranges); len(missing) > 0 && p.findSkips != nil {
		p.findSkips(run.animeID, run.episode, missing)
	}
	if len(ranges) == len(run.skips) {
		return
	}
	run.skips, run.ending = ranges, player.EndingStart(ranges)
	if taker, ok := pl.(interface{ SetSkipRanges([]player.SkipRange) }); ok {
		taker.SetSkipRanges(run.auto.Skipped(ranges))
	}
}

func (run *desktopRun) jumped(from, to float64, since time.Duration) bool {
	if step := to - from; step >= -3 && step <= 5+2*since.Seconds() {
		return false
	}
	if math.Abs(to-run.startAt) < 10 {
		return false
	}
	for _, r := range run.auto.Skipped(run.skips) {
		if math.Abs(to-r.End) < 5 {
			return false
		}
	}
	return true
}

func reachedEnd(position, duration, ending float64) bool {
	return duration <= 0 || position >= duration*0.9 || duration-position <= 30 ||
		ending > duration/2 && position >= ending
}

const readyLead = 3 * time.Minute

func (p *Playback) readyAhead(run desktopRun, position, duration float64) bool {
	if duration <= 0 || duration-position > readyLead.Seconds() {
		return false
	}
	ctx, cancel := context.WithTimeout(context.Background(), readyLead)
	if run.hash != "" && !p.whole(ctx, run.hash, run.file) {

		cancel()
		return false
	}
	go func() {
		defer cancel()
		if _, err := p.ReadyNext(ctx, run.animeID, run.episode); err != nil {
			p.log.Debug("next episode not readied", "anime", run.animeID, "episode", run.episode, "err", err)
		}
	}()
	return true
}
