package library

import (
	"cmp"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"log/slog"
	"maps"
	"math"
	"os"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"

	"yoru/internal/indexer"
	"yoru/internal/parse"
	"yoru/internal/score"
	"yoru/internal/store"
	"yoru/internal/torrent"
)

const prepareRetry = 10 * time.Minute

var prepareWait = 45 * time.Second

const lookupWait = 5 * time.Second

type Prefetcher struct {
	store   *store.Store
	finder  *Finder
	torrent *torrent.Client
	log     *slog.Logger

	mu sync.Mutex

	running map[string]chan struct{}

	attempted map[string]time.Time

	prepared map[string]preparedRelease
	asked    uint64
	ruledAt  time.Time

	claimed map[string]int

	leading map[string]map[*leadClaim]bool
	leadSeq uint64
	posted  map[string]postedLead
	rankOf  func(store.EpisodeRef) int

	fetching map[string]*inFlightFetch

	room func(ctx context.Context, need int64, animeID int) bool
	full map[int]fullStop

	idle       map[string]idleSince
	slow       map[string]time.Time
	switched   map[string][]time.Time
	userPaused map[string]bool

	onSlow func(animeID, episode int)

	linePaused func() bool
}

func (p *Prefetcher) WhenSlow(f func(animeID, episode int)) {
	p.mu.Lock()
	p.onSlow = f
	p.mu.Unlock()
}

func (p *Prefetcher) reportSlow(animeID, episode int) {
	p.mu.Lock()
	f := p.onSlow
	p.mu.Unlock()
	if f != nil {
		f(animeID, episode)
	}
}

var (
	errReleasePaused = errors.New("its release is paused; resume it, or change the release")
	errEpisodePaused = errors.New("this episode is paused; resume it to download")
)

func FileKey(hash string, index int) string {
	return fmt.Sprintf("%s/%d", strings.ToLower(hash), index)
}

func (p *Prefetcher) SetUserPaused(hash string, paused bool) {
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.userPaused == nil {
		p.userPaused = map[string]bool{}
	}
	if paused {
		p.userPaused[strings.ToLower(hash)] = true
	} else {
		delete(p.userPaused, strings.ToLower(hash))
	}
}

func (p *Prefetcher) pausedByUser(hash string) bool {
	p.mu.Lock()
	defer p.mu.Unlock()
	return p.userPaused[strings.ToLower(hash)]
}

func (p *Prefetcher) narrowPause(ctx context.Context, hash string, except int) {
	hash = strings.ToLower(hash)
	if !p.pausedByUser(hash) {
		return
	}
	var id int
	var held bool
	if p.torrent != nil {
		live, _ := p.torrent.Live(ctx)
		id, held = live[hash]
	}
	parts, _ := p.store.DownloadParts(ctx)
	for _, part := range parts[hash] {
		if part.FileIndex == except || part.Complete {
			continue
		}
		if held {
			if err := p.torrent.IncludeFile(ctx, id, part.FileIndex, false); err != nil {
				p.log.Debug("keep the rest of a paused pack paused", "torrent", id, "err", err)
			}
		}
		k := FileKey(hash, part.FileIndex)
		p.SetUserPaused(k, true)
		if err := p.store.SetHandPaused(ctx, k, true); err != nil {
			p.log.Warn("remember a pause by hand", "err", err)
		}
	}
}

func (p *Prefetcher) Unpause(ctx context.Context, rec store.TorrentRecord) {
	keys := []string{strings.ToLower(rec.InfoHash), FileKey(rec.InfoHash, rec.FileIndex)}
	if p.torrent != nil {
		p.narrowPause(ctx, keys[0], rec.FileIndex)
	}
	var was []string
	for _, k := range keys {
		if p.pausedByUser(k) {
			was = append(was, k)
			p.SetUserPaused(k, false)
			if err := p.store.SetHandPaused(ctx, k, false); err != nil {
				p.log.Warn("forget a pause by hand", "err", err)
			}
		}
	}
	if len(was) == 0 || p.torrent == nil {
		return
	}
	live, err := p.torrent.Live(ctx)
	if err != nil {
		return
	}
	if id, ok := live[keys[0]]; ok {
		if rec.FileIndex >= 0 {
			p.torrent.IncludeFile(ctx, id, rec.FileIndex, true)
		}
		p.torrent.Start(ctx, id)
	}
	p.log.Info("a download paused by hand was asked for again", "anime", rec.AnimeID, "episode", rec.EpKey)
}

func (p *Prefetcher) standDown(ctx context.Context, animeID, episode int) {
	rec, ok := p.held(ctx, animeID, episode)
	if !ok || rec.FileIndex < 0 || p.store.TorrentEpisodeCount(ctx, rec.InfoHash) < 2 ||
		p.store.FileComplete(ctx, rec.InfoHash, rec.FileIndex) {
		return
	}
	if playing, err := p.pinned(ctx, rec.InfoHash); err != nil || playing {
		return
	}
	live, err := p.torrent.Live(ctx)
	if err != nil {
		return
	}
	if id, ok := live[strings.ToLower(rec.InfoHash)]; ok {
		if err := p.torrent.IncludeFile(ctx, id, rec.FileIndex, false); err != nil {
			p.log.Debug("stand an episode of a pack down", "torrent", id, "err", err)
		}
	}
}

type inFlightFetch struct {
	added chan struct{}
	done  chan struct{}
	once  sync.Once
	rec   store.TorrentRecord

	hash      string
	taken     bool
	abandoned bool
}

const (
	healthySwarm = 10
	slowSwitches = 2
	slowForget   = 6 * time.Hour
	silentForget = 2 * time.Hour
	slowWindow   = 3 * time.Minute
	silentAfter  = 2 * time.Minute
	slowShare    = 0.25

	silentSetting = "downloads.silent"
)

func (p *Prefetcher) ruleOut(animeID, episode int, hash string) int {
	p.mu.Lock()
	defer p.mu.Unlock()
	now := time.Now()
	if p.slow == nil {
		p.slow, p.switched = map[string]time.Time{}, map[string][]time.Time{}
	}
	for h, until := range p.slow {
		if !now.Before(until) {
			delete(p.slow, h)
		}
	}
	for k, times := range p.switched {
		if times = slices.DeleteFunc(times, func(at time.Time) bool { return now.Sub(at) >= slowForget }); len(times) == 0 {
			delete(p.switched, k)
		} else {
			p.switched[k] = times
		}
	}
	p.slow[strings.ToLower(hash)] = now.Add(slowForget)
	key := fetchKey(animeID, episode)
	p.switched[key] = append(p.switched[key], now)
	return len(p.switched[key])
}

func (p *Prefetcher) passSilent(ctx context.Context, hashes []string) {
	if len(hashes) == 0 {
		return
	}
	until := time.Now().Add(silentForget)
	p.passUntil(hashes, until)
	silent := p.silentBefore(ctx)
	for _, h := range hashes {
		h = strings.ToLower(h)
		silent[h] = until
		p.log.Info("a release sent nothing while another one did; the next episodes try others first", "hash", h, "for", silentForget)
	}
	raw, err := json.Marshal(silent)
	if err == nil {
		err = p.store.SetSetting(ctx, silentSetting, string(raw))
	}
	if err != nil {
		p.log.Warn("remember the releases that sent nothing", "err", err)
	}
}

func (p *Prefetcher) passUntil(hashes []string, until time.Time) {
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.slow == nil {
		p.slow, p.switched = map[string]time.Time{}, map[string][]time.Time{}
	}
	for _, h := range hashes {
		if h = strings.ToLower(h); until.After(p.slow[h]) {
			p.slow[h] = until
		}
	}
}

func (p *Prefetcher) silentBefore(ctx context.Context) map[string]time.Time {
	silent := map[string]time.Time{}
	raw, err := p.store.Setting(ctx, silentSetting)
	if err == nil && raw != "" {
		err = json.Unmarshal([]byte(raw), &silent)
	}
	if err != nil {
		p.log.Warn("read the releases that sent nothing", "err", err)
		return map[string]time.Time{}
	}
	now := time.Now()
	maps.DeleteFunc(silent, func(_ string, until time.Time) bool {
		return !now.Before(until) || until.Sub(now) > silentForget
	})
	return silent
}

func (p *Prefetcher) RecallSilent(ctx context.Context) {
	for h, until := range p.silentBefore(ctx) {
		p.passUntil([]string{h}, until)
	}
}

func (p *Prefetcher) ruledOut(hash string) bool {
	p.mu.Lock()
	defer p.mu.Unlock()
	until, ok := p.slow[strings.ToLower(hash)]
	return ok && time.Now().Before(until)
}

func (p *Prefetcher) passOver(ctx context.Context, rec store.TorrentRecord) bool {
	if p.chosenBeforeRules(ctx, rec) {
		return true
	}
	if rec.InfoHash == "" || rec.Manual || !p.ruledOut(rec.InfoHash) ||
		p.store.FileComplete(ctx, rec.InfoHash, rec.FileIndex) {
		return false
	}
	live, err := p.torrent.Live(ctx)
	if err != nil {
		return true
	}
	id, ok := live[strings.ToLower(rec.InfoHash)]
	if !ok {
		return true
	}
	stats, err := p.torrent.Stats(ctx, id)
	if err != nil {
		return true
	}
	have, whole := stats.ProgressBytes, stats.TotalBytes
	if rec.FileIndex >= 0 && rec.FileIndex < len(stats.FileProgress) {
		have, whole = stats.FileProgress[rec.FileIndex], rec.TotalSize
	} else if stats.Finished {
		return false
	}
	return whole <= 0 || float64(have)/float64(whole)*100 < keepPercent
}

const keepPercent = 50

func (p *Prefetcher) switches(animeID, episode int) int {
	p.mu.Lock()
	defer p.mu.Unlock()
	n := 0
	for _, at := range p.switched[fetchKey(animeID, episode)] {
		if time.Since(at) < slowForget {
			n++
		}
	}
	return n
}

var errOvertaken = errors.New("episode fetched by another path")

func fetchKey(animeID, episode int) string { return fmt.Sprintf("fetch:%d/%d", animeID, episode) }

func (p *Prefetcher) beginFetch(animeID, episode int) (*inFlightFetch, bool) {
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.fetching == nil {
		p.fetching = map[string]*inFlightFetch{}
	}
	key := fetchKey(animeID, episode)
	if _, busy := p.fetching[key]; busy {
		return nil, false
	}
	f := &inFlightFetch{added: make(chan struct{}), done: make(chan struct{})}
	p.fetching[key] = f
	return f, true
}

func (p *Prefetcher) endFetch(animeID, episode int, f *inFlightFetch) {
	p.mu.Lock()
	delete(p.fetching, fetchKey(animeID, episode))
	p.unclaimLocked(f.hash)
	p.mu.Unlock()
	f.once.Do(func() { close(f.added) })
	close(f.done)
}

func (p *Prefetcher) setTorrent(f *inFlightFetch, rec store.TorrentRecord) {
	p.mu.Lock()
	f.rec = rec
	p.mu.Unlock()
	if rec.InfoHash != "" {
		f.once.Do(func() { close(f.added) })
	}
}

func (p *Prefetcher) Fetching(animeID, episode int) (store.TorrentRecord, bool) {
	if p == nil {
		return store.TorrentRecord{}, false
	}
	p.mu.Lock()
	defer p.mu.Unlock()
	f := p.fetching[fetchKey(animeID, episode)]
	if f == nil || f.rec.InfoHash == "" {
		return store.TorrentRecord{}, false
	}
	f.taken = true
	return f.rec, true
}

func (p *Prefetcher) peekFetching(animeID, episode int) (store.TorrentRecord, bool) {
	if p == nil {
		return store.TorrentRecord{}, false
	}
	p.mu.Lock()
	defer p.mu.Unlock()
	f := p.fetching[fetchKey(animeID, episode)]
	if f == nil || f.rec.InfoHash == "" {
		return store.TorrentRecord{}, false
	}
	return f.rec, true
}

func (p *Prefetcher) takenOver(f *inFlightFetch) bool {
	p.mu.Lock()
	defer p.mu.Unlock()
	if f.taken {
		f.abandoned = true
	}
	return f.taken
}

func (p *Prefetcher) HandBack(animeID, episode int, hash string) bool {
	if p == nil {
		return false
	}
	p.mu.Lock()
	defer p.mu.Unlock()
	f := p.fetching[fetchKey(animeID, episode)]
	if f == nil || f.abandoned || !strings.EqualFold(f.rec.InfoHash, hash) {
		return false
	}
	f.taken = false
	return true
}

func (p *Prefetcher) inFlight(animeID, episode int) *inFlightFetch {
	p.mu.Lock()
	defer p.mu.Unlock()
	return p.fetching[fetchKey(animeID, episode)]
}

func (p *Prefetcher) WithRoom(room func(ctx context.Context, need int64, animeID int) bool) *Prefetcher {
	p.room = room
	return p
}

func (p *Prefetcher) claim(f *inFlightFetch, hash string) {
	p.mu.Lock()
	defer p.mu.Unlock()
	if f.hash != "" {
		p.unclaimLocked(f.hash)
	}
	f.hash = strings.ToLower(hash)
	if f.hash != "" {
		p.claimLocked(f.hash)
	}
}

func (p *Prefetcher) claimLocked(hash string) {
	if p.claimed == nil {
		p.claimed = map[string]int{}
	}
	p.claimed[hash]++
}

func (p *Prefetcher) unclaimLocked(hash string) {
	if hash == "" {
		return
	}
	if p.claimed[hash]--; p.claimed[hash] <= 0 {
		delete(p.claimed, hash)
	}
}

func (p *Prefetcher) claimWhile(hash string) func() {
	hash = strings.ToLower(hash)
	p.mu.Lock()
	p.claimLocked(hash)
	p.mu.Unlock()
	var once sync.Once
	return func() {
		once.Do(func() {
			p.mu.Lock()
			p.unclaimLocked(hash)
			p.mu.Unlock()
		})
	}
}

func (p *Prefetcher) discardIfAlone(ctx context.Context, id int, hash string) {
	if p.claims(hash) > 1 {
		p.log.Info("leaving a release this episode gave up: another episode downloads from it", "torrent", id)
		return
	}
	discardUnclaimed(ctx, p.store, p.torrent, p.log, id, hash)
}

func (p *Prefetcher) Claimed(hash string) bool {
	return p.claims(hash) > 0
}

func (p *Prefetcher) claimedNow() int {
	p.mu.Lock()
	defer p.mu.Unlock()
	return len(p.claimed)
}

func (p *Prefetcher) claims(hash string) int {
	p.mu.Lock()
	defer p.mu.Unlock()
	return p.claimed[strings.ToLower(hash)]
}

type leadClaim struct {
	ref  store.EpisodeRef
	file int
	seq  uint64
}

type postedLead struct {
	file int
	at   time.Time
}

var leadRetry = 15 * time.Second

func (p *Prefetcher) RankLeads(f func(store.EpisodeRef) int) {
	p.mu.Lock()
	p.rankOf = f
	p.mu.Unlock()
}

func (p *Prefetcher) claimLead(hash string, ref store.EpisodeRef, file int) *leadClaim {
	p.mu.Lock()
	defer p.mu.Unlock()
	p.leadSeq++
	c := &leadClaim{ref: ref, file: file, seq: p.leadSeq}
	if p.leading == nil {
		p.leading = map[string]map[*leadClaim]bool{}
	}
	if p.leading[hash] == nil {
		p.leading[hash] = map[*leadClaim]bool{}
	}
	p.leading[hash][c] = true
	return c
}

func (p *Prefetcher) dropLead(ctx context.Context, id int, hash string, c *leadClaim) {
	p.mu.Lock()
	delete(p.leading[hash], c)
	left := len(p.leading[hash])
	if left == 0 {
		delete(p.leading, hash)
		delete(p.posted, hash)
	}
	p.mu.Unlock()
	ctx, cancel := context.WithTimeout(context.WithoutCancel(ctx), 10*time.Second)
	defer cancel()
	if left > 0 {
		p.keepLead(ctx, id, hash, nil)
		return
	}
	if err := p.torrent.NoFileFirst(ctx, id); err != nil {
		p.log.Debug("let a pack go back to its own order", "torrent", id, "err", err)
	}
}

func (p *Prefetcher) keepLead(ctx context.Context, id int, hash string, stats *torrent.Stats) {
	p.mu.Lock()
	claims := make([]leadClaim, 0, len(p.leading[hash]))
	for c := range p.leading[hash] {
		claims = append(claims, *c)
	}
	rank := p.rankOf
	p.mu.Unlock()
	if len(claims) == 0 {
		return
	}
	order := func(c leadClaim) int {
		if rank == nil {
			return 0
		}
		return rank(c.ref)
	}
	best := claims[0]
	for _, c := range claims[1:] {
		if r, b := order(c), order(best); r < b || (r == b && c.seq < best.seq) {
			best = c
		}
	}
	if stats != nil && stats.First != nil && *stats.First == best.file {
		return
	}
	now := time.Now()
	p.mu.Lock()
	last, sent := p.posted[hash]
	if sent && last.file == best.file && now.Sub(last.at) < leadRetry {
		p.mu.Unlock()
		return
	}
	if p.posted == nil {
		p.posted = map[string]postedLead{}
	}
	p.posted[hash] = postedLead{file: best.file, at: now}
	p.mu.Unlock()
	if err := p.torrent.FileFirst(ctx, id, best.file); err != nil && ctx.Err() == nil {
		p.log.Debug("download a pack episode first", "torrent", id, "file", best.file, "err", err)
	}
}

func (p *Prefetcher) includedFiles(ctx context.Context, engineID int) []bool {
	if p == nil || p.torrent == nil || engineID <= 0 {
		return nil
	}
	stats, err := p.torrent.Stats(ctx, engineID)
	if err != nil {
		return nil
	}
	return stats.FileIncluded
}

func (p *Prefetcher) packed(ctx context.Context, rec store.TorrentRecord) bool {
	if p == nil || p.torrent == nil || rec.EngineID <= 0 {
		return false
	}
	d, err := p.torrent.Details(ctx, rec.EngineID)
	return err == nil && torrent.EpisodeFiles(d.Files) > 1
}

var preparedFresh = 30 * time.Minute

type preparedRelease struct {
	result score.Result
	next   []score.Result
	held   map[string]bool
	at     time.Time
}

func NewPrefetcher(s *store.Store, f *Finder, tc *torrent.Client, log *slog.Logger) *Prefetcher {
	return &Prefetcher{
		store: s, finder: f, torrent: tc, log: log,
		running:   map[string]chan struct{}{},
		attempted: map[string]time.Time{},
		prepared:  map[string]preparedRelease{},
	}
}

func (p *Prefetcher) prepareWanted() bool {
	global, err := p.store.Prefs(context.Background(), 0)
	return err == nil && global.Bool("playback.prepare_next")
}

func prepareKey(animeID, episode int) string {
	return fmt.Sprintf("prepare:%d/%d", animeID, episode)
}

func (p *Prefetcher) ahead() (count int, sequels bool) {
	global, err := p.store.Prefs(context.Background(), 0)
	if err != nil || !global.Bool("cache.prefetch_next") {
		return 0, false
	}
	return min(max(global.Int("cache.prefetch_count"), 1), 2), global.Bool("cache.prefetch_sequel")
}

func withinShow(picks []store.Pick, fromList, animeID int) []store.Pick {
	last := animeID
	if fromList > 0 {
		last = picks[fromList-1].AnimeID
	}
	for i := fromList; i < len(picks); i++ {
		if picks[i].AnimeID != last {
			return picks[:i]
		}
	}
	return picks
}

func (p *Prefetcher) Next(animeID, episode, season int, prefs score.Preferences) {
	if p == nil || p.torrent == nil || animeID == 0 || episode <= 0 {
		return
	}
	count, sequels := p.ahead()
	if count == 0 || (p.linePaused != nil && p.linePaused()) {
		return
	}

	key := fmt.Sprintf("%d/%d", animeID, episode)
	p.mu.Lock()
	if _, busy := p.running[key]; busy {
		p.mu.Unlock()
		return
	}
	done := make(chan struct{})
	p.running[key] = done
	delete(p.full, animeID)
	p.mu.Unlock()

	var freeOnce sync.Once
	free := func() {
		freeOnce.Do(func() {
			p.mu.Lock()
			if p.running[key] == done {
				delete(p.running, key)
			}
			p.mu.Unlock()
			close(done)
		})
	}

	go func() {
		defer free()

		ctx, cancel := context.WithTimeout(context.Background(), time.Duration(count)*30*time.Minute)
		defer cancel()

		picks, fromList, err := p.store.PlayOrder(ctx, animeID, episode, count)
		if err != nil {
			return
		}
		if !sequels {
			picks = withinShow(picks, fromList, animeID)
		}
		for i, next := range picks {
			nextPrefs, nextSeason := p.prefsOf(ctx, next.AnimeID, animeID, prefs, season)
			id, started, err := p.fetch(ctx, next.AnimeID, next.Episode, nextSeason, nextPrefs, false)
			if err != nil {
				if !errors.Is(err, errOvertaken) {
					p.log.Info("next episode not downloaded ahead", "anime", next.AnimeID, "episode", next.Episode, "err", err)
				}
				var full noRoom
				if errors.As(err, &full) {
					p.stoppedFull(animeID, fullStop{animeID: next.AnimeID, episode: next.Episode, need: full.need,
						again: func() { p.Next(animeID, episode, season, prefs) }})
				}
				return
			}
			if !started {
				id, started = p.carryOn(ctx, next.AnimeID, next.Episode)
			}
			if !started {
				continue
			}
			if i == len(picks)-1 {
				free()
			}
			unclaim := p.claimHeld(ctx, next.AnimeID, next.Episode)
			err = p.torrent.Await(ctx, id, prefetchStall)
			unclaim()
			if err != nil && i < len(picks)-1 {
				p.log.Debug("prefetch stopped waiting", "anime", next.AnimeID, "episode", next.Episode, "err", err)
				return
			}
		}
	}()
}

func (p *Prefetcher) carryOn(ctx context.Context, animeID, episode int) (int, bool) {
	rec, ok := p.held(ctx, animeID, episode)
	if !ok || p.pausedByUser(rec.InfoHash) || p.pausedByUser(FileKey(rec.InfoHash, rec.FileIndex)) {
		return 0, false
	}
	if _, ok := localCopy(ctx, p.store, p.log, animeID, episode); ok {
		return 0, false
	}
	if old, ok, err := p.store.FinishedForEpisode(ctx, animeID, epKey(episode)); err == nil && ok && old.Aside {
		return 0, false
	}
	id, running, err := p.resume(ctx, rec)
	return id, err == nil && running
}

func (p *Prefetcher) claimHeld(ctx context.Context, animeID, episode int) func() {
	rec, ok := p.held(ctx, animeID, episode)
	if !ok {
		return func() {}
	}
	return p.claimWhile(rec.InfoHash)
}

const prefetchStall = 3 * time.Minute

func (p *Prefetcher) Prepare(animeID, episode, season int, prefs score.Preferences) {
	if p == nil {
		return
	}
	ctx := context.Background()
	picks, _, err := p.store.PlayOrder(ctx, animeID, episode, 1)
	if err != nil || len(picks) == 0 {
		return
	}
	next := picks[0]
	prefs, season = p.prefsOf(ctx, next.AnimeID, animeID, prefs, season)
	p.PrepareTarget(next.AnimeID, next.Episode, season, prefs)
}

func (p *Prefetcher) prefsOf(ctx context.Context, animeID, playing int, prefs score.Preferences, season int) (score.Preferences, int) {
	if animeID == playing {
		return prefs, season
	}
	resolved, err := p.store.Prefs(ctx, animeID)
	if err != nil {
		return score.DefaultPreferences(), 0
	}
	return Preferences(resolved), 0
}

func (p *Prefetcher) PrepareTarget(animeID, episode, season int, prefs score.Preferences) {
	if p == nil || p.torrent == nil || animeID == 0 || episode <= 0 {
		return
	}
	if !p.prepareWanted() {
		return
	}
	p.resolveAsync(animeID, episode, season, prefs)
}

func (p *Prefetcher) Ahead(animeID, episode, season int, prefs score.Preferences) {
	if p == nil || p.torrent == nil || animeID == 0 || episode <= 0 {
		return
	}
	p.resolveAsync(animeID, episode, season, prefs)
}

func (p *Prefetcher) resolveAsync(animeID, episode, season int, prefs score.Preferences) {
	key := prepareKey(animeID, episode)

	p.mu.Lock()
	if _, busy := p.running[key]; busy {
		p.mu.Unlock()
		return
	}
	if at, tried := p.attempted[key]; tried && time.Since(at) < prepareRetry {
		p.mu.Unlock()
		return
	}
	if got, ok := p.prepared[key]; ok && time.Since(got.at) < preparedFresh {
		p.mu.Unlock()
		return
	}
	done := make(chan struct{})
	p.running[key] = done
	p.mu.Unlock()

	go func() {
		ctx, cancel := context.WithTimeout(context.Background(), 5*time.Minute)
		defer cancel()

		err := p.prepare(ctx, animeID, episode, season, prefs)

		p.mu.Lock()
		delete(p.running, key)
		if err != nil {
			for k, at := range p.attempted {
				if time.Since(at) >= prepareRetry {
					delete(p.attempted, k)
				}
			}
			p.attempted[key] = time.Now()
		} else {
			delete(p.attempted, key)
		}
		p.mu.Unlock()
		close(done)

		if err != nil {
			p.log.Debug("prepare skipped", "anime", animeID, "episode", episode, "err", err)
		}
	}()
}

func (p *Prefetcher) AwaitPrepare(ctx context.Context, animeID, episode int) {
	if p == nil {
		return
	}
	ctx, cancel := context.WithTimeout(ctx, prepareWait)
	defer cancel()
	lookup, enough := context.WithTimeout(ctx, lookupWait)
	defer enough()
	p.awaitResolve(lookup, animeID, episode)

	p.mu.Lock()
	f := p.fetching[fetchKey(animeID, episode)]
	p.mu.Unlock()
	if f == nil {
		return
	}
	p.log.Info("waiting for the download already started for it", "anime", animeID, "episode", episode)
	select {
	case <-f.added:
	case <-ctx.Done():
	}
}

func (p *Prefetcher) awaitResolve(ctx context.Context, animeID, episode int) {
	p.mu.Lock()
	done := p.running[prepareKey(animeID, episode)]
	p.mu.Unlock()
	if done == nil {
		return
	}

	p.log.Info("waiting for the release already being made ready",
		"anime", animeID, "episode", episode)
	select {
	case <-done:
	case <-ctx.Done():
	}
}

func (p *Prefetcher) held(ctx context.Context, animeID, episode int) (store.TorrentRecord, bool) {
	rec, ok, err := p.store.TorrentForEpisode(ctx, animeID, epKey(episode))
	if err != nil || !ok || !heldStands(ctx, p.store, p.finder, animeID, episode, rec) {
		return store.TorrentRecord{}, false
	}
	return rec, true
}

func (p *Prefetcher) prepare(ctx context.Context, animeID, episode, season int, prefs score.Preferences) error {
	if _, ok := p.held(ctx, animeID, episode); ok || p.inFlight(animeID, episode) != nil {
		return nil
	}

	if _, ok := localCopy(ctx, p.store, p.log, animeID, episode); ok {
		return nil
	}

	if total := p.store.LastEpisode(ctx, animeID); total > 0 && episode > total {
		return nil
	}

	p.mu.Lock()
	asked := p.asked
	p.mu.Unlock()
	held, _ := p.store.ShowTorrents(ctx, animeID)
	found, err := p.finder.Find(ctx, Request{
		AnimeID: animeID, Episode: episode, Season: season, Prefs: prefs,
	})
	if err != nil {
		return err
	}
	if found.Best == nil {
		return fmt.Errorf("no release found")
	}
	p.mu.Lock()
	outdated := p.asked != asked
	p.mu.Unlock()
	if outdated {
		return nil
	}

	p.storePrepared(animeID, episode, found.toTry()...)
	p.mu.Lock()
	if got, ok := p.prepared[prepareKey(animeID, episode)]; ok {
		got.held = held
		p.prepared[prepareKey(animeID, episode)] = got
	}
	p.mu.Unlock()
	p.log.Info("next episode resolved", "anime", animeID, "episode", episode, "group", found.Best.Release.Group)
	return nil
}

func (p *Prefetcher) dropBeforePack(ctx context.Context, animeID, episode int) {
	key := prepareKey(animeID, episode)
	p.mu.Lock()
	got, ok := p.prepared[key]
	p.mu.Unlock()
	if !ok || got.held == nil {
		return
	}
	now, err := p.store.ShowTorrents(ctx, animeID)
	if err != nil || now[strings.ToLower(got.result.Torrent.InfoHash)] {
		return
	}
	live, err := p.torrent.Live(ctx)
	if err != nil {
		return
	}
	for hash := range now {
		id, running := live[hash]
		if got.held[hash] || !running {
			continue
		}
		if d, err := p.torrent.Details(ctx, id); err != nil || torrent.EpisodeFiles(d.Files) < 2 {
			continue
		}
		p.mu.Lock()
		delete(p.prepared, key)
		p.mu.Unlock()
		p.log.Info("a pack of the show came in since this episode was looked up; looking again", "anime", animeID, "episode", episode)
		return
	}
}

func (p *Prefetcher) PrefsChanged() {
	if p == nil {
		return
	}
	p.mu.Lock()
	defer p.mu.Unlock()
	p.asked++
	p.ruledAt = time.Now()
	clear(p.prepared)
	clear(p.attempted)
	p.finder.forgetNone()
}

func (p *Prefetcher) chosenBeforeRules(ctx context.Context, rec store.TorrentRecord) bool {
	if p == nil || rec.InfoHash == "" || rec.Manual {
		return false
	}
	p.mu.Lock()
	changed := p.ruledAt
	p.mu.Unlock()
	if changed.IsZero() {
		return false
	}
	at := p.store.ReadiedAt(ctx, rec.InfoHash, rec.FileIndex)
	return at > 0 && at <= changed.Unix() && !p.store.FileComplete(ctx, rec.InfoHash, rec.FileIndex)
}

func (p *Prefetcher) storePrepared(animeID, episode int, ranked ...score.Result) {
	now := time.Now()
	p.mu.Lock()
	defer p.mu.Unlock()
	for k, v := range p.prepared {
		if now.Sub(v.at) > preparedFresh {
			delete(p.prepared, k)
		}
	}
	p.prepared[prepareKey(animeID, episode)] = preparedRelease{result: ranked[0], next: ranked[1:], at: now}
}

func (p *Prefetcher) TakePrepared(animeID, episode int) (score.Result, bool) {
	ranked := p.takeRanked(animeID, episode)
	if len(ranked) == 0 {
		return score.Result{}, false
	}
	return ranked[0], true
}

func (p *Prefetcher) takeRanked(animeID, episode int) []score.Result {
	if p == nil {
		return nil
	}
	key := prepareKey(animeID, episode)
	p.mu.Lock()
	defer p.mu.Unlock()
	got, ok := p.prepared[key]
	if !ok {
		return nil
	}
	delete(p.prepared, key)
	if time.Since(got.at) > preparedFresh {
		return nil
	}
	return append([]score.Result{got.result}, got.next...)
}

func (p *Prefetcher) Download(ctx context.Context, animeID, episode, season int, prefs score.Preferences, stall time.Duration) error {
	return p.DownloadRelease(ctx, animeID, episode, season, prefs, stall, "")
}

func (p *Prefetcher) DownloadRelease(ctx context.Context, animeID, episode, season int, prefs score.Preferences, stall time.Duration, pick string) error {
	if p == nil || p.torrent == nil {
		return fmt.Errorf("torrent engine unavailable")
	}
	for {
		err := p.download(ctx, animeID, episode, season, prefs, stall, pick)
		if !errors.Is(err, errOvertaken) {
			return err
		}
		if f := p.inFlight(animeID, episode); f != nil {
			select {
			case <-f.done:
			case <-ctx.Done():
				return ctx.Err()
			}
		}
	}
}

func (p *Prefetcher) download(ctx context.Context, animeID, episode, season int, prefs score.Preferences, stall time.Duration, pick string) error {
	switching := pick == ""
	for {
		err := p.downloadOnce(ctx, animeID, episode, season, prefs, stall, pick, true)
		var slow *torrent.SlowError
		if !errors.As(err, &slow) {
			return err
		}
		if switching && p.replaceable(ctx, animeID, episode) && p.switchAway(ctx, animeID, episode, season, prefs, slow) {
			continue
		}
		p.reportSlow(animeID, episode)
		switching = false
		if ctx.Err() != nil {
			p.stop(context.WithoutCancel(ctx), slow.ID, -1, false, "was stood down while slow", ctx.Err())
			return ctx.Err()
		}
	}
}

func (p *Prefetcher) replaceable(ctx context.Context, animeID, episode int) bool {
	if p.switches(animeID, episode) >= slowSwitches {
		return false
	}
	rec, ok := p.held(ctx, animeID, episode)
	return !ok || (!rec.Manual && !p.ruledOut(rec.InfoHash))
}

func (p *Prefetcher) switchAway(ctx context.Context, animeID, episode, season int, prefs score.Preferences, slow *torrent.SlowError) bool {
	d, err := p.torrent.Details(ctx, slow.ID)
	if err != nil {
		return false
	}
	rec, held := p.held(ctx, animeID, episode)
	percent := slow.Percent
	if stats, err := p.torrent.Stats(ctx, slow.ID); err == nil && held && rec.TotalSize > 0 &&
		rec.FileIndex >= 0 && rec.FileIndex < len(stats.FileProgress) {
		percent = float64(stats.FileProgress[rec.FileIndex]) / float64(rec.TotalSize) * 100
	}
	if percent >= keepPercent {
		return false
	}
	hash := strings.ToLower(d.InfoHash)
	if playing, err := p.pinned(ctx, ""); err != nil || playing {
		return false
	}
	dead := percent <= 0 && slow.Rate <= 0
	if !p.replacement(ctx, animeID, episode, season, prefs, hash, dead) {
		p.log.Info("queued release downloads slowly, but nothing else could replace it",
			"anime", animeID, "episode", episode, "release", d.Name)
		return false
	}
	shared := p.store.TorrentEpisodeCount(ctx, hash) > 1 || p.claims(hash) > 0
	if !shared && !p.torrent.InCache(ctx, slow.ID) {
		p.log.Warn("not replacing a slow release outside the cache folder", "torrent", slow.ID, "release", d.Name)
		return false
	}
	p.ruleOut(animeID, episode, hash)
	if shared {
		if held && rec.FileIndex >= 0 && strings.EqualFold(rec.InfoHash, hash) {
			if err := p.torrent.IncludeFile(ctx, slow.ID, rec.FileIndex, false); err != nil {
				p.log.Debug("stop fetching the switched episode", "torrent", slow.ID, "err", err)
			}
		}
		myFile := -1
		if held && strings.EqualFold(rec.InfoHash, hash) {
			myFile = rec.FileIndex
		}
		p.stop(context.WithoutCancel(ctx), slow.ID, myFile, false, "this episode switched away from", slow)
		p.log.Info("queued release downloads too slowly, switching this episode; the pack keeps what other episodes have",
			"anime", animeID, "episode", episode, "release", d.Name, "kbps", int(slow.Rate/1024))
		return true
	}
	p.log.Info("queued release downloads too slowly, switching",
		"anime", animeID, "episode", episode, "release", d.Name, "kbps", int(slow.Rate/1024), "percent", int(slow.Percent))
	if err := p.torrent.Delete(ctx, slow.ID); err != nil {
		p.log.Warn("remove slow release", "torrent", slow.ID, "err", err)
	}
	if err := p.store.DropTorrentCache(ctx, hash); err != nil {
		p.log.Warn("forget slow release", "torrent", slow.ID, "err", err)
	}
	return true
}

func (p *Prefetcher) alternative(ctx context.Context, animeID, episode, season int, prefs score.Preferences, slow string) bool {
	return p.replacement(ctx, animeID, episode, season, prefs, slow, false)
}

func (p *Prefetcher) replacement(ctx context.Context, animeID, episode, season int, prefs score.Preferences, slow string, dead bool) bool {
	found, err := p.finder.Find(ctx, Request{AnimeID: animeID, Episode: episode, Season: season, Prefs: prefs})
	if err != nil {
		return false
	}
	need, rank := 1, 0.0
	for _, r := range found.Results {
		if !dead && strings.EqualFold(r.Torrent.InfoHash, slow) {
			rank = score.ResolutionRank(r.Release.Resolution, prefs)
			if r.Torrent.SeedersKnown {
				need = min(r.Torrent.Seeders+1, healthySwarm)
			}
		}
	}
	return slices.ContainsFunc(found.Results, func(r score.Result) bool {
		return r.AutoPick && !strings.EqualFold(r.Torrent.InfoHash, slow) && !p.ruledOut(r.Torrent.InfoHash) &&
			!p.pausedByUser(r.Torrent.InfoHash) && r.Torrent.SeedersKnown && r.Torrent.Seeders >= max(need, 1) &&
			score.ResolutionRank(r.Release.Resolution, prefs) >= rank
	})
}

func (p *Prefetcher) keepEpisode(ctx context.Context, hash string, index int) error {
	if index >= 0 {
		if kept, err := p.store.KeepFile(ctx, hash, index, true); err != nil || kept {
			return err
		}
	}
	_, err := p.store.KeepDownload(ctx, hash, true)
	return err
}

func (p *Prefetcher) pinned(ctx context.Context, hash string) (bool, error) {
	entries, err := p.store.CacheEntries(ctx)
	if err != nil {
		return false, err
	}
	for _, e := range entries {
		if e.Pinned && (hash == "" || strings.EqualFold(e.InfoHash, hash)) {
			return true, nil
		}
	}
	return false, nil
}

func (p *Prefetcher) downloadOnce(ctx context.Context, animeID, episode, season int, prefs score.Preferences, stall time.Duration, pick string, paced bool) error {
	if rec, ok := p.held(ctx, animeID, episode); ok && (pick == "" || strings.EqualFold(rec.InfoHash, pick)) &&
		(pick != "" || !p.passOver(ctx, rec)) {
		if pick != "" {
			p.Unpause(ctx, rec)
		}
		if pick == "" && p.pausedByUser(rec.InfoHash) {
			return errReleasePaused
		}
		if pick == "" && p.pausedByUser(FileKey(rec.InfoHash, rec.FileIndex)) {
			return errEpisodePaused
		}
		if err := p.keepEpisode(ctx, rec.InfoHash, rec.FileIndex); err != nil {
			return err
		}
		id, running, err := p.resume(ctx, rec)
		switch {
		case errors.Is(err, errNotInEngine):
		case err != nil:
			return err
		case !running:
			return nil
		default:
			done := p.claimWhile(rec.InfoHash)
			defer done()
			return p.awaitPaced(ctx, id, stall, animeID, paced, rec)
		}
	}

	id, started, err := p.fetchRelease(ctx, animeID, episode, season, prefs, true, pick, wholeEpisode)
	if err != nil || !started {
		return err
	}
	rec, ok := p.held(ctx, animeID, episode)
	if ok {
		done := p.claimWhile(rec.InfoHash)
		defer done()
	} else {
		rec = store.TorrentRecord{FileIndex: -1}
	}
	return p.awaitPaced(ctx, id, stall, animeID, paced, rec)
}

func (p *Prefetcher) awaitPaced(ctx context.Context, id int, stall time.Duration, animeID int, paced bool, rec store.TorrentRecord) error {
	pace := torrent.Pace{File: rec.FileIndex, FileSize: rec.TotalSize}
	if rec.FileIndex < 0 {
		pace.FileSize = 0
	}
	if paced {
		episodeBytes := rec.TotalSize
		if episodeBytes <= 0 {
			if stats, err := p.torrent.Stats(ctx, id); err == nil {
				episodeBytes = stats.TotalBytes
			}
		}
		if episodeBytes > 0 {
			runtime := p.store.EpisodeRuntime(ctx, animeID)
			if runtime <= 0 {
				runtime = 24
			}
			pace.MinRate = slowShare * float64(episodeBytes) / float64(runtime*60)
		}
		if p.limitIsWhy(ctx, pace.MinRate) {
			pace.MinRate = 0
		}
		pace.Window, pace.FewPeers = slowWindow, fewPeers
		if pace.MinRate > 0 {
			pace.Silent = silentAfter
		}
	}
	waiting := fmt.Sprintf("%d/%s/%s", animeID, rec.EpKey, cmp.Or(strings.ToLower(rec.InfoHash), strconv.Itoa(id)))
	idle := p.idleOf(waiting)
	pace.Idle = &idle
	if rec.FileIndex >= 0 && rec.EpKey != "" && rec.InfoHash != "" {
		hash := strings.ToLower(rec.InfoHash)
		claim := p.claimLead(hash, store.EpisodeRef{AnimeID: animeID, EpKey: rec.EpKey}, rec.FileIndex)
		defer p.dropLead(ctx, id, hash, claim)
		p.keepLead(ctx, id, hash, nil)
		pace.Each = func(s torrent.Stats) { p.keepLead(ctx, id, hash, &s) }
	}
	err := p.torrent.AwaitPaced(ctx, id, stall, pace)
	var slow *torrent.SlowError
	if errors.As(err, &slow) && p.limitIsWhy(ctx, pace.MinRate) {
		pace.MinRate, pace.Silent, slow = 0, 0, nil
		err = p.torrent.AwaitPaced(ctx, id, stall, pace)
	}
	var stalled *torrent.StallError
	p.keepIdle(waiting, idle, err == nil || errors.As(err, &stalled))
	if err != nil && !errors.Is(err, torrent.ErrPaused) && !errors.As(err, &slow) {
		p.stop(context.WithoutCancel(ctx), id, rec.FileIndex, true, "did not finish", err)
	}
	return err
}

type idleSince struct {
	torrent.Idle
	at time.Time
}

func (p *Prefetcher) idleOf(key string) torrent.Idle {
	p.mu.Lock()
	defer p.mu.Unlock()
	maps.DeleteFunc(p.idle, func(_ string, i idleSince) bool { return time.Since(i.at) >= slowForget })
	return p.idle[key].Idle
}

func (p *Prefetcher) keepIdle(key string, idle torrent.Idle, over bool) {
	p.mu.Lock()
	defer p.mu.Unlock()
	if over {
		delete(p.idle, key)
		return
	}
	if p.idle == nil {
		p.idle = map[string]idleSince{}
	}
	p.idle[key] = idleSince{idle, time.Now()}
}

func (p *Prefetcher) limitIsWhy(ctx context.Context, need float64) bool {
	global, err := p.store.Prefs(ctx, 0)
	if err != nil {
		return false
	}
	limit := global.Int64("downloads.limit_bytes")
	return limit > 0 && float64(limit) < 2*need*float64(max(p.claimedNow(), 1))
}

func (p *Prefetcher) stop(ctx context.Context, id, fileIndex int, claimed bool, what string, reason error) {
	if p.playing(ctx, id) {
		p.log.Info("leaving a download that "+what+" running: it is playing", "torrent", id, "reason", reason)
		return
	}
	mine := 0
	if claimed {
		mine = 1
	}
	if d, err := p.torrent.Details(ctx, id); err == nil && p.claims(d.InfoHash) > mine {
		p.log.Info("leaving a download that "+what+" running: another episode downloads from it", "torrent", id, "reason", reason)
		return
	}
	if fileIndex >= 0 {
		d, derr := p.torrent.Details(ctx, id)
		if st, err := p.torrent.Stats(ctx, id); err == nil && derr == nil && otherWanted(st, d.Files, fileIndex) {
			if err := p.torrent.IncludeFile(ctx, id, fileIndex, false); err != nil {
				p.log.Debug("stop one episode of a pack", "torrent", id, "err", err)
			}
			p.log.Info("stopping one episode of a pack; the rest keeps downloading", "torrent", id, "reason", reason)
			return
		}
	}
	p.log.Info("stopping a download that "+what, "torrent", id, "reason", reason)
	if err := p.torrent.Pause(ctx, id); err != nil {
		p.log.Warn("stop abandoned download", "torrent", id, "err", err)
	}
}

func (p *Prefetcher) aheadCovers(playing int, next store.Pick, fromList bool) bool {
	count, sequels := p.ahead()
	return count > 0 && (sequels || fromList || next.AnimeID == playing)
}

type readyBefore struct {
	paused   bool
	included bool
}

func (p *Prefetcher) leaveRunning(ctx context.Context, id, fileIndex int) (bool, readyBefore) {
	st, err := p.torrent.Stats(ctx, id)
	if err != nil || st.Finished {
		return true, readyBefore{}
	}
	included := fileIndex < 0 || fileIndex >= len(st.FileIncluded) || st.FileIncluded[fileIndex]
	if st.State == "paused" {
		return false, readyBefore{paused: true, included: included}
	}
	return included, readyBefore{included: included}
}

func (p *Prefetcher) filePlaying(ctx context.Context, rec store.TorrentRecord) bool {
	entries, err := p.store.CacheEntries(ctx)
	if err != nil {
		return false
	}
	for _, e := range entries {
		if e.Pinned && strings.EqualFold(e.InfoHash, rec.InfoHash) && (e.FileIndex == rec.FileIndex || e.FileIndex == store.WholeTorrent) {
			return true
		}
	}
	return false
}

func (p *Prefetcher) rest(ctx context.Context, id int, rec store.TorrentRecord, loaded bool, was readyBefore) (alone, rested bool) {
	inUse := p.playing(ctx, id) || p.claims(rec.InfoHash) > 0
	shared := inUse
	if !shared && rec.FileIndex >= 0 {
		d, derr := p.torrent.Details(ctx, id)
		st, serr := p.torrent.Stats(ctx, id)
		shared = derr == nil && serr == nil && otherWanted(st, d.Files, rec.FileIndex)
	}
	switch {
	case was.paused:
		if !was.included && rec.FileIndex >= 0 {
			if err := p.torrent.IncludeFile(ctx, id, rec.FileIndex, false); err != nil {
				p.log.Debug("put the readied episode of a pack back", "torrent", id, "err", err)
				return false, false
			}
		}
		if inUse {
			break
		}
		if err := p.torrent.Pause(ctx, id); err != nil {
			p.log.Debug("put the readied download back to paused", "torrent", id, "err", err)
			return false, false
		}
		alone = !shared
	case !shared:
		if err := p.torrent.Pause(ctx, id); err != nil {
			p.log.Debug("rest the readied episode", "torrent", id, "err", err)
			return false, false
		}
		alone = true
	case rec.FileIndex >= 0:
		if err := p.torrent.IncludeFile(ctx, id, rec.FileIndex, false); err != nil {
			p.log.Debug("rest the readied episode of a pack", "torrent", id, "err", err)
			return false, false
		}
	default:
		return false, false
	}
	if !loaded {
		p.log.Info("next episode's start did not load in time; it waits until it plays",
			"anime", rec.AnimeID, "episode", rec.EpKey, "torrent", id)
		return alone, true
	}
	p.log.Info("next episode's start is loaded; the rest waits until it plays",
		"anime", rec.AnimeID, "episode", rec.EpKey, "torrent", id)
	return alone, true
}

func (p *Prefetcher) playing(ctx context.Context, id int) bool {
	d, err := p.torrent.Details(ctx, id)
	if err != nil || d.InfoHash == "" {
		return false
	}
	playing, _ := p.pinned(ctx, d.InfoHash)
	return playing
}

func localCopy(ctx context.Context, st *store.Store, log *slog.Logger, animeID, episode int) (store.LocalFile, bool) {
	files, err := st.LocalCopies(ctx, animeID, episode)
	if err != nil {
		return store.LocalFile{}, false
	}
	for _, f := range files {
		_, err := os.Stat(f.Path)
		if err == nil {
			return f, true
		}
		if !errors.Is(err, fs.ErrNotExist) || rootAway(ctx, st) {
			log.Warn("library file can't be reached now", "path", f.Path, "err", err)
			continue
		}
		log.Warn("library file gone; marking it missing", "path", f.Path)
		if err := st.MarkLocalMissing(ctx, f.ID); err != nil {
			return store.LocalFile{}, false
		}
	}
	return store.LocalFile{}, false
}

var errNotInEngine = errors.New("not held by the engine")

func (p *Prefetcher) resume(ctx context.Context, rec store.TorrentRecord) (id int, running bool, err error) {
	live, err := p.torrent.Live(ctx)
	if err != nil {
		return 0, false, err
	}
	id, ok := live[strings.ToLower(rec.InfoHash)]
	if !ok {
		return 0, false, errNotInEngine
	}
	if rec.FileIndex >= 0 {
		if err := p.torrent.IncludeFile(ctx, id, rec.FileIndex, true); err != nil {
			p.log.Debug("include the episode's file", "torrent", id, "err", err)
		}
	}
	stats, err := p.torrent.Stats(ctx, id)
	if err != nil {
		return 0, false, err
	}
	if _, _, done := (torrent.Pace{File: rec.FileIndex, FileSize: rec.TotalSize}).Progress(stats); done {
		return id, false, nil
	}

	if stats.State == "live" {
		return id, true, nil
	}
	if err := p.torrent.Start(ctx, id); err != nil {
		p.log.Debug("resume part-downloaded episode", "torrent", id, "err", err)
	}
	p.log.Info("resuming part-downloaded episode", "anime", rec.AnimeID, "episode", rec.EpKey)
	return id, true, nil
}

func (p *Prefetcher) inEngine(ctx context.Context, animeID, episode int) bool {
	rec, ok := p.held(ctx, animeID, episode)
	if !ok {
		return false
	}
	live, err := p.torrent.Live(ctx)
	if err != nil {
		return true
	}
	_, ok = live[strings.ToLower(rec.InfoHash)]
	return ok
}

const fetchAttempts = 3

var prefetchWarmCap = 5 * time.Minute

var ErrSeedersSilent = errors.New("the seeders never answered")

func (p *Prefetcher) fetch(ctx context.Context, animeID, episode, season int, prefs score.Preferences, keep bool) (int, bool, error) {
	return p.fetchRelease(ctx, animeID, episode, season, prefs, keep, "", wholeEpisode)
}

const (
	readiedRoom  = 64 << 20
	wholeEpisode = math.MaxInt64
)

func (f *Finder) byHash(ctx context.Context, animeID, episode, season int, hash string) score.Result {
	req, scope := f.packRequest(ctx, animeID, episode, season)
	total, _ := f.store.EpisodeCount(ctx, animeID)
	return score.Result{Candidate: score.Candidate{
		Torrent:       indexer.Torrent{InfoHash: strings.ToLower(hash), Indexer: "nyaa"},
		Release:       parse.Release{Batch: true},
		Film:          f.filmKey(ctx, animeID, episode),
		OnePart:       req.Film,
		Movie:         req.Movie,
		Own:           req.Words,
		TotalEpisodes: total,
		Episode:       episode,
		Numbers:       fileNumbers(ctx, f.store, animeID, episode),
		Season:        scope.Season,
		Counted:       scope.Counted,
		Others:        scope.Others,
		Named:         scope.Named,
		Listed:        scope.Listed,
	}}
}

func (p *Prefetcher) fetchRelease(ctx context.Context, animeID, episode, season int, prefs score.Preferences, keep bool, pick string, loads int64) (int, bool, error) {
	flight, ok := p.beginFetch(animeID, episode)
	if !ok {
		return 0, false, errOvertaken
	}
	defer p.endFetch(animeID, episode, flight)

	prior, _ := p.held(ctx, animeID, episode)
	if pick == "" && p.inEngine(ctx, animeID, episode) && !p.passOver(ctx, prior) {
		return 0, false, nil
	}

	if _, ok := localCopy(ctx, p.store, p.log, animeID, episode); ok {
		return 0, false, nil
	}

	var usage store.CacheUsage
	if !keep {
		var err error
		if usage, err = p.store.CacheUsage(ctx); err != nil {
			return 0, false, err
		}
		if p.room == nil && usage.Budget > 0 && usage.Bytes >= usage.Budget {
			return 0, false, fmt.Errorf("cache at budget")
		}
	}

	if total := p.store.LastEpisode(ctx, animeID); !keep && total > 0 && episode > total {
		return 0, false, nil
	}

	var best score.Result
	var inspected, added *torrent.Torrent
	var file torrent.File
	var index int
	var putBack func(context.Context)
	lastErr := fmt.Errorf("no release found")
	var silent error
	var stale, mute []string
	allowRuled, skippedRuled, skippedPaused, attempted := pick != "", false, false, false
	addFirst := func(results []score.Result) error {
		tried := 0
		for _, cand := range results {
			if (!cand.AutoPick && pick == "") || tried >= fetchAttempts || slices.Contains(stale, cand.Torrent.InfoHash) {
				continue
			}
			if pick == "" && p.pausedByUser(cand.Torrent.InfoHash) {
				skippedPaused = true
				continue
			}
			if ruled := p.ruledOut(cand.Torrent.InfoHash); pick == "" && ruled != allowRuled {
				skippedRuled = skippedRuled || ruled
				continue
			}
			if need := min(loads, cand.EpisodeBytes()); !keep && usage.Budget > 0 && usage.Bytes+need > usage.Budget {
				if p.room == nil || !p.room(ctx, need, animeID) {
					return noRoom{need: need}
				}
				if after, err := p.store.CacheUsage(ctx); err == nil {
					usage = after
				}
			}
			tried++
			attempted = true

			inspect := p.torrent.Inspect
			if pick != "" {
				inspect = p.torrent.InspectPicked
			}
			ins, err := inspect(ctx, cand.Torrent.Magnet())
			if err != nil {
				lastErr = err
				if swarmFailure(err) {
					silent = err
				}
				continue
			}
			f, i, err := automaticFile(ins.Details.Files, cand)
			if errors.Is(err, errTooLarge) {
				lastErr = &undelivered{message: tooLargeInPack(episode), cause: err}
				continue
			}
			if err != nil {
				lastErr = notDelivered(episode, pick != "", []error{err}, 0)
				continue
			}
			if pick != "" {
				p.Unpause(ctx, store.TorrentRecord{InfoHash: cand.Torrent.InfoHash, FileIndex: i, AnimeID: animeID, EpKey: epKey(episode)})
			}
			before := p.asItWas(ctx, cand.Torrent.InfoHash, i)
			a, err := p.torrent.Add(ctx, cand.Torrent.Magnet(), f)
			if err != nil {
				lastErr = err
				continue
			}
			best, inspected, file, index, added, putBack = cand, ins, f, i, a, before
			return nil
		}
		return nil
	}

	letGo := func() {
		clean := context.WithoutCancel(ctx)
		p.setTorrent(flight, store.TorrentRecord{})
		if putBack != nil {
			putBack(clean)
			return
		}
		p.discardIfAlone(clean, added.ID, best.Torrent.InfoHash)
	}

	choice := func() func() {
		r, ins, a, f, i, back := best, inspected, added, file, index, putBack
		return func() { best, inspected, added, file, index, putBack = r, ins, a, f, i, back }
	}

	torrentRecord := func() store.TorrentRecord {
		return store.TorrentRecord{
			InfoHash:  best.Torrent.InfoHash,
			EngineID:  added.ID,
			Name:      inspected.Details.Name,
			Title:     best.Torrent.Title,
			TotalSize: file.Length,
			AnimeID:   animeID,
			EpKey:     epKey(episode),
			FileIndex: index,
			FilePath:  file.Name,
			Manual:    pick != "",
			Picked:    pick != "",
		}
	}

	record := func(ctx context.Context) error {
		rec, stands := p.held(ctx, animeID, episode)
		if stands && !strings.EqualFold(rec.InfoHash, best.Torrent.InfoHash) &&
			!strings.EqualFold(rec.InfoHash, prior.InfoHash) {
			return errOvertaken
		}
		allowed := []string{prior.InfoHash}
		if !stands {
			if old, found, err := p.store.TorrentForEpisode(ctx, animeID, epKey(episode)); err == nil && found {
				allowed = append(allowed, old.InfoHash)
			}
		}
		if err := p.store.RecordTorrentUnlessOvertaken(ctx, torrentRecord(), allowed); err != nil {
			if errors.Is(err, store.ErrRecordOvertaken) {
				return errOvertaken
			}
			return err
		}
		if keep {
			if err := p.keepEpisode(ctx, best.Torrent.InfoHash, index); err != nil {
				return err
			}
		}
		return nil
	}

	remember := func() bool {
		switch err := record(context.WithoutCancel(ctx)); {
		case errors.Is(err, errOvertaken):
			letGo()
			return false
		case err != nil:
			p.log.Warn("record interrupted download", "err", err)
		}
		return true
	}

	start := func() error {
		p.claim(flight, best.Torrent.InfoHash)
		p.setTorrent(flight, torrentRecord())
		err := p.torrent.WaitLive(ctx, added.ID, 2*time.Minute)
		if err == nil {
			warm, cancel := context.WithTimeout(ctx, prefetchWarmCap)
			err = p.torrent.Prewarm(warm, added.ID, index, 2<<20)
			cancel()
			if err != nil && ctx.Err() == nil && errors.Is(err, context.DeadlineExceeded) {
				err = fmt.Errorf("%w: %v", ErrSeedersSilent, err)
			}
		}
		if err != nil && p.takenOver(flight) {
			return errOvertaken
		}
		if err != nil && errors.Is(context.Cause(ctx), errRemoved) {
			letGo()
			return err
		}
		if err != nil && ctx.Err() != nil && !remember() {
			return err
		}
		if err != nil {
			p.stop(context.WithoutCancel(ctx), added.ID, index, true, "did not start", err)
		}
		return err
	}

	var ranked []score.Result
	if pick == "" {
		wait, cancel := context.WithTimeout(ctx, prepareWait)
		p.awaitResolve(wait, animeID, episode)
		cancel()
		p.dropBeforePack(ctx, animeID, episode)
		ranked = p.takeRanked(animeID, episode)
	}
	if len(ranked) > 0 && !p.ruledOut(ranked[0].Torrent.InfoHash) {
		rel := ranked[0]
		if err := addFirst([]score.Result{rel}); err != nil {
			p.storePrepared(animeID, episode, ranked...)
			return 0, false, err
		}
		if added != nil {
			err := start()
			if err != nil && (ctx.Err() != nil || errors.Is(err, errOvertaken)) {
				return 0, false, err
			}
			if err != nil {
				p.log.Info("release resolved ahead did not start, searching", "anime", animeID, "episode", episode)
				letGo()
				stale, added, lastErr = append(stale, rel.Torrent.InfoHash), nil, err
				if swarmFailure(err) {
					silent, mute = err, append(mute, rel.Torrent.InfoHash)
				}
			}
		}
	}
	if added == nil {
		byHash := false
		found, err := p.finder.Find(ctx, Request{
			AnimeID: animeID, Episode: episode, Season: season, Prefs: prefs,
		})
		if err != nil {
			return 0, false, err
		}
		results := found.Results
		if pick != "" {
			results = slices.DeleteFunc(slices.Clone(results), func(r score.Result) bool {
				return !strings.EqualFold(r.Torrent.InfoHash, pick)
			})
			if len(results) == 0 {
				byHash = true
				results = []score.Result{p.finder.byHash(ctx, animeID, episode, season, pick)}
			}
		}
		choose := func() error {
			allowRuled, skippedRuled = pick != "", false
			if err := addFirst(results); err != nil {
				return err
			}
			if added == nil && skippedRuled {
				allowRuled = true
				if err := addFirst(results); err != nil {
					return err
				}
			}
			if more := score.Fallbacks(results); added == nil && pick == "" && !skippedPaused && len(more) > 0 {
				allowRuled = false
				prior := lastErr
				if err := addFirst(more); err != nil {
					return err
				}
				if added == nil && swarmFailure(prior) {
					lastErr = prior
				}
			}
			if packs := score.SpecialPacks(results, prefs); added == nil && pick == "" && !skippedPaused && len(packs) > 0 {
				if aired, _ := p.store.EpisodeAired(ctx, animeID, episode); aired {
					allowRuled = false
					before := attempted
					if err := addFirst(packs); err != nil {
						return err
					}
					attempted = before || !errors.Is(lastErr, errNotInside)
				}
			}
			return nil
		}
		if err := choose(); err != nil {
			return 0, false, err
		}
		if added == nil && byHash {
			return 0, false, fmt.Errorf("no site lists that release now, and it could not be fetched without one: %w", lastErr)
		}
		if added == nil && skippedPaused {
			return 0, false, errReleasePaused
		}
		if added == nil && silent != nil && (errors.Is(lastErr, errNotInside) || errors.Is(lastErr, errTooLarge)) {
			return 0, false, silent
		}
		if added == nil && !attempted && pick == "" {
			aired, airsAt := p.store.EpisodeAired(ctx, animeID, episode)
			err := noRelease(found, PlayRequest{AnimeID: animeID, Episode: episode, Prefs: prefs}, aired, airsAt)
			if aired && found.Problem != "" {
				err = someSitesSilent{err}
			}
			return 0, false, err
		}
		if added == nil {
			return 0, false, lastErr
		}
		for {
			err := start()
			if err == nil {
				break
			}
			if ctx.Err() != nil || errors.Is(err, errOvertaken) {
				return 0, false, err
			}
			if pick == "" && errors.Is(err, ErrSeedersSilent) && len(stale) < fetchAttempts-1 {
				dead, hash := choice(), best.Torrent.InfoHash
				stale, mute, added = append(stale, hash), append(mute, hash), nil
				p.setTorrent(flight, store.TorrentRecord{})
				if cerr := choose(); cerr == nil && added != nil {
					next := choice()
					dead()
					p.log.Info("a release sent nothing, trying the next one", "anime", animeID, "episode", episode, "release", best.Torrent.Title)
					letGo()
					next()
					continue
				}
				dead()
			}
			if errors.Is(context.Cause(ctx), errRemoved) {
				letGo()
			} else {
				remember()
			}
			return 0, false, err
		}
	}
	if pick == "" {
		p.passSilent(context.WithoutCancel(ctx), mute)
	}

	switch err := record(ctx); {
	case errors.Is(err, errOvertaken):
		p.log.Info("another release was recorded for the episode meanwhile; this one goes",
			"anime", animeID, "episode", episode)
		letGo()
		return 0, false, err
	case err != nil:
		return added.ID, true, err
	}
	dropSuperseded(ctx, p.store, p.torrent, p.log, animeID, epKey(episode), nil)

	p.log.Info("fetched episode",
		"anime", animeID, "episode", episode, "group", best.Release.Group, "kept", keep)
	return added.ID, true, nil
}

func (p *Prefetcher) asItWas(ctx context.Context, hash string, fileIndex int) func(context.Context) {
	live, err := p.torrent.Live(ctx)
	if err != nil {
		return nil
	}
	id, held := live[strings.ToLower(hash)]
	if !held {
		return nil
	}
	before, err := p.torrent.Stats(ctx, id)
	if err != nil {
		return func(context.Context) {}
	}
	included := fileIndex < 0 || fileIndex >= len(before.FileIncluded) || before.FileIncluded[fileIndex]
	return func(ctx context.Context) {
		if !included {
			if err := p.torrent.IncludeFile(ctx, id, fileIndex, false); err != nil {
				p.log.Debug("leave a download as it was", "torrent", id, "err", err)
			}
		}
		if p.playing(ctx, id) || p.claims(hash) > 1 {
			return
		}
		back := p.torrent.Start
		if before.State == "paused" {
			back = p.torrent.Pause
		}
		if err := back(ctx, id); err != nil {
			p.log.Debug("leave a download as it was", "torrent", id, "err", err)
		}
	}
}

func otherWanted(st torrent.Stats, files []torrent.File, fileIndex int) bool {
	for i, on := range st.FileIncluded {
		if i == fileIndex || !on {
			continue
		}
		if i >= len(st.FileProgress) || i >= len(files) {
			return true
		}
		if st.FileProgress[i] < files[i].Length {
			return true
		}
	}
	return false
}
