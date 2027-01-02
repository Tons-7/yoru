package library

import (
	"cmp"
	"context"
	"errors"
	"fmt"
	"log/slog"
	"maps"
	"math"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"

	"yoru/internal/disk"
	"yoru/internal/score"
	"yoru/internal/store"
	"yoru/internal/torrent"
	"yoru/internal/transcode"
)

type Downloader struct {
	store    *store.Store
	prefetch *Prefetcher
	prefs    func(ctx context.Context, animeID int) score.Preferences
	log      *slog.Logger

	wake chan struct{}

	stopping   sync.Mutex
	mu         sync.Mutex
	running    map[string]*inFlight
	forced     map[store.EpisodeRef]bool
	workers    sync.WaitGroup
	userPaused map[string]bool
	watching   map[string]struct{}
	through    map[string]struct{}
	arrived    func(ctx context.Context, session string) bool
	paused     bool
	metered    bool
	dir        string
	short      int64
	shortDrive string
	driveGone  bool
	engineGone time.Time
	unsearched time.Time
	aside      map[string]bool
	turns      int
}

const MinFree = 2 << 30

var (
	freeSpace = knownFree
	diskSpace = disk.Space
)

func knownFree(dir string) (int64, string, error) {
	free, total, drive, err := diskSpace(dir)
	if err == nil && total <= 0 {
		return math.MaxInt64, drive, nil
	}
	return free, drive, err
}

func (d *Downloader) WithRoom(dir string) *Downloader { d.dir = dir; return d }

func (d *Downloader) Short() (free int64, drive string) {
	if d == nil {
		return 0, ""
	}
	d.mu.Lock()
	defer d.mu.Unlock()
	return d.short, d.shortDrive
}

func (d *Downloader) roomy() bool {
	if d.dir == "" {
		return true
	}
	free, drive, err := freeSpace(d.dir)
	away := err != nil && d.driveAway()
	d.mu.Lock()
	defer d.mu.Unlock()
	if away != d.driveGone {
		d.driveGone = away
		if away {
			d.log.Warn("the downloads drive can't be reached; the queue waits for it", "dir", d.dir, "err", err)
		} else {
			d.log.Info("the downloads drive is back; the queue carries on", "dir", d.dir)
		}
	}
	if err != nil {
		return !away
	}
	was := d.short
	if free >= MinFree {
		d.short = 0
		if was > 0 {
			d.log.Info("room on the downloads drive again; the queue carries on", "free", free)
		}
		return true
	}
	d.short, d.shortDrive = max(free, 1), drive
	if was == 0 {
		d.log.Warn("downloads drive nearly full; the queue waits for room", "free", free, "drive", drive)
	}
	return false
}

func (d *Downloader) driveAway() bool {
	if d.dir == "" {
		return false
	}
	if _, _, err := freeSpace(d.dir); err == nil {
		return false
	}
	if _, err := os.Stat(d.dir); err == nil {
		return false
	}
	above := filepath.Dir(d.dir)
	if drive := filepath.VolumeName(d.dir); drive != "" {
		above = drive + string(filepath.Separator)
	}
	_, err := os.Stat(above)
	return err != nil
}

var (
	engineRecheck = 10 * time.Second
	searchRetry   = 2 * time.Minute
	searchRetries = 30 * time.Minute
	releaseRetry  = 30 * time.Minute
	releaseSoon   = 48 * time.Hour
)

var errDriveAway = errors.New("the drive for downloads can't be reached")

func (d *Downloader) engineAway(ctx context.Context) bool {
	if d.prefetch == nil || d.prefetch.torrent == nil {
		return false
	}
	_, err := d.prefetch.torrent.Live(ctx)
	return errors.Is(err, torrent.ErrUnavailable)
}

func (d *Downloader) engineAnswers(ctx context.Context) bool {
	d.mu.Lock()
	since := d.engineGone
	d.mu.Unlock()
	if since.IsZero() {
		return true
	}
	if time.Since(since) < engineRecheck {
		return false
	}
	away := d.engineAway(ctx)
	d.mu.Lock()
	defer d.mu.Unlock()
	if away {
		d.engineGone = time.Now()
		return false
	}
	d.engineGone = time.Time{}
	d.log.Info("the torrent engine answers again; the queue carries on")
	return true
}

func (d *Downloader) searchWait() time.Duration {
	d.mu.Lock()
	defer d.mu.Unlock()
	if d.unsearched.IsZero() {
		d.unsearched = time.Now()
	}
	return min(max(time.Since(d.unsearched), searchRetry), searchRetries)
}

func (d *Downloader) waitOut(ctx context.Context, next store.QueuedDownload, err error) bool {
	var failed searchFailed
	var none *NoRelease
	if err == nil || errors.As(err, &none) {
		d.mu.Lock()
		d.unsearched = time.Time{}
		d.mu.Unlock()
	}
	if err == nil {
		return false
	}
	wait := time.Duration(0)
	switch {
	case d.driveAway():
		err = errDriveAway
	case errors.Is(err, torrent.ErrUnavailable) || d.engineAway(ctx):
		d.mu.Lock()
		d.engineGone = time.Now()
		d.mu.Unlock()
		d.log.Info("the torrent engine is waiting; the queue waits with it",
			"anime", next.AnimeID, "episode", next.Episode, "reason", err)
		if _, err := d.store.RequeueActive(ctx, next.AnimeID, next.EpKey); err != nil {
			d.log.Warn("requeue a download the engine could not take", "err", err)
		}
		return true
	case errors.As(err, &failed):
		wait = d.searchWait()
	case none != nil && !none.Unaired && d.store.AiredSince(ctx, next.AnimeID, next.Episode, time.Now().Add(-releaseSoon)):
		wait = releaseRetry
	case swarmFailure(err) && next.Attempts >= queueRetries && d.offline(ctx, next):
		err, wait = describe(err), d.searchWait()
	default:
		return false
	}
	d.log.Info("queued episode keeps its place and is tried again later",
		"anime", next.AnimeID, "episode", next.Episode, "in", wait, "reason", err)
	if err := d.store.Postpone(ctx, next.AnimeID, next.EpKey, err, time.Now().Add(wait)); err != nil {
		d.log.Warn("postpone queued download", "err", err)
	}
	return true
}

func (d *Downloader) offline(ctx context.Context, next store.QueuedDownload) bool {
	_, err := d.prefetch.finder.Find(ctx, Request{
		AnimeID: next.AnimeID, Episode: next.Episode, Season: next.Season, Prefs: d.prefs(ctx, next.AnimeID),
	})
	var failed searchFailed
	return errors.As(err, &failed)
}

func (d *Downloader) setAside(hashes []string) {
	d.mu.Lock()
	defer d.mu.Unlock()
	if d.aside == nil {
		d.aside = map[string]bool{}
	}
	for _, h := range hashes {
		d.aside[strings.ToLower(h)] = true
	}
}

func (d *Downloader) queuedHashes(ctx context.Context, running []*inFlight) map[string]bool {
	queued := map[string]bool{}
	if d.prefetch == nil {
		return queued
	}
	for _, f := range running {
		episode, _ := strconv.Atoi(f.epKey)
		if rec, ok := d.prefetch.peekFetching(f.animeID, episode); ok {
			queued[strings.ToLower(rec.InfoHash)] = true
		}
		if rec, ok, err := d.store.TorrentForEpisode(ctx, f.animeID, f.epKey); err == nil && ok {
			queued[strings.ToLower(rec.InfoHash)] = true
		}
	}
	return queued
}

func (d *Downloader) pauseLoose(ctx context.Context, queued map[string]bool) {
	if d.prefetch == nil || d.prefetch.torrent == nil {
		return
	}
	entries, err := d.store.CacheEntries(ctx)
	if err != nil {
		d.log.Warn("pause what downloads outside the queue", "err", err)
		return
	}
	spared := map[string]bool{}
	for _, e := range entries {
		if e.Pinned {
			spared[strings.ToLower(e.InfoHash)] = true
		}
	}
	var loose []string
	paused, _, _, err := d.prefetch.torrent.PauseUnfinished(ctx, func(hash string) bool {
		if !spared[hash] && !queued[hash] {
			loose = append(loose, hash)
		}
		return spared[hash]
	})
	if err != nil {
		d.log.Warn("pause what downloads outside the queue", "err", err)
		return
	}
	d.setAside(loose)
	if paused > 0 {
		d.log.Info("downloads outside the queue paused with it", "paused", paused)
	}
}

func (d *Downloader) resumeLoose(ctx context.Context) {
	d.mu.Lock()
	aside := d.aside
	d.aside = nil
	d.mu.Unlock()
	if len(aside) == 0 || d.prefetch == nil || d.prefetch.torrent == nil {
		return
	}
	live, err := d.prefetch.torrent.Live(ctx)
	if err != nil {
		d.log.Warn("resume what downloaded outside the queue", "err", err)
		return
	}
	for hash := range aside {
		id, ok := live[hash]
		if !ok || d.userPausedHash(hash) {
			continue
		}
		if stats, err := d.prefetch.torrent.Stats(ctx, id); err != nil || stats.Finished || stats.State != "paused" {
			continue
		}
		if err := d.prefetch.torrent.Start(ctx, id); err != nil {
			d.log.Debug("resume a download outside the queue", "torrent", id, "err", err)
		}
	}
}

func (d *Downloader) WhenArrived(f func(ctx context.Context, session string) bool) {
	if d == nil {
		return
	}
	d.mu.Lock()
	d.arrived = f
	d.mu.Unlock()
}

func (d *Downloader) NameFound(items []store.QueuedDownload) {
	if d == nil {
		return
	}
	for i, q := range items {
		if q.State != "active" {
			continue
		}
		if rec, ok := d.prefetch.peekFetching(q.AnimeID, q.Episode); ok {
			items[i].Found = cmp.Or(rec.Title, rec.Name)
		}
	}
}

func (d *Downloader) Watching() bool {
	if d == nil {
		return false
	}
	d.mu.Lock()
	defer d.mu.Unlock()
	return !d.stopped() && d.holding()
}

func (d *Downloader) holding() bool {
	for id := range d.watching {
		if _, past := d.through[transcode.BaseID(id)]; !past {
			return true
		}
	}
	return false
}

func (d *Downloader) Proceed() {
	if d == nil {
		return
	}
	d.mu.Lock()
	d.through = map[string]struct{}{}
	for id := range d.watching {
		d.through[transcode.BaseID(id)] = struct{}{}
	}
	d.mu.Unlock()
	d.Wake()
}

func (d *Downloader) releaseArrived(ctx context.Context) {
	d.mu.Lock()
	arrived := d.arrived
	sessions := make([]string, 0, len(d.watching))
	for id := range d.watching {
		sessions = append(sessions, id)
	}
	d.mu.Unlock()
	if arrived == nil {
		return
	}
	for _, id := range sessions {
		if arrived(ctx, id) {
			d.log.Info("the episode playing has downloaded; the queue carries on", "session", id)
			d.Release(id)
		}
	}
}

const pausedSetting = "downloads.paused"

func (d *Downloader) Paused() bool {
	if d == nil {
		return false
	}
	d.mu.Lock()
	defer d.mu.Unlock()
	return d.paused
}

func (d *Downloader) SetPaused(ctx context.Context, paused bool) error {
	if d == nil {
		return nil
	}
	d.stopping.Lock()
	defer d.stopping.Unlock()
	if err := d.store.SetSetting(ctx, pausedSetting, fmt.Sprint(paused)); err != nil {
		return err
	}
	d.mu.Lock()
	d.paused = paused
	metered := d.metered
	d.mu.Unlock()

	if metered {
		return nil
	}
	d.carryOut(ctx, paused)
	return nil
}

func (d *Downloader) Metered() bool {
	if d == nil {
		return false
	}
	d.mu.Lock()
	defer d.mu.Unlock()
	return d.metered
}

func (d *Downloader) SetMetered(ctx context.Context, metered bool) {
	if d == nil {
		return
	}
	d.stopping.Lock()
	defer d.stopping.Unlock()
	d.mu.Lock()
	changed := d.metered != metered
	d.metered = metered
	paused := d.paused
	d.mu.Unlock()
	if !changed {
		return
	}
	d.log.Info("mobile data for downloads", "waits", metered)
	if !paused {
		d.carryOut(ctx, metered)
	}
}

func (d *Downloader) stopped() bool { return d.paused || d.metered }

func (d *Downloader) Stopped() bool {
	if d == nil {
		return false
	}
	d.mu.Lock()
	defer d.mu.Unlock()
	return d.stopped()
}

func (d *Downloader) carryOut(ctx context.Context, stop bool) {
	if !stop {
		d.resumeLoose(ctx)
		d.Wake()
		return
	}
	d.mu.Lock()
	running := d.runningLocked()
	d.mu.Unlock()
	queued := d.queuedHashes(ctx, running)
	if len(running) > 0 {
		d.log.Info("download queue paused")
		for _, f := range running {
			f.stop()
		}
	}
	d.pauseLoose(ctx, queued)
	awaitStopped(ctx, running)
}

const pauseShows = time.Second

func awaitStopped(ctx context.Context, running []*inFlight) {
	ctx, cancel := context.WithTimeout(ctx, pauseShows)
	defer cancel()
	for _, f := range running {
		if f.ended == nil {
			continue
		}
		select {
		case <-f.ended:
		case <-ctx.Done():
			return
		}
	}
}

func (d *Downloader) runningLocked() []*inFlight {
	out := make([]*inFlight, 0, len(d.running))
	for _, f := range d.running {
		out = append(out, f)
	}
	return out
}

func (d *Downloader) force(animeID int, epKey string) {
	d.mu.Lock()
	defer d.mu.Unlock()
	d.forceLocked(animeID, epKey, true)
}

func (d *Downloader) forceLocked(animeID int, epKey string, whileWatching bool) {
	if d.forced == nil {
		d.forced = map[store.EpisodeRef]bool{}
	}
	d.forced[store.EpisodeRef{AnimeID: animeID, EpKey: epKey}] = whileWatching
}

var slowHold = 5 * time.Minute

func (d *Downloader) markSlow(animeID, episode int) {
	key := lineKey(animeID, strconv.Itoa(episode))
	now := time.Now()
	d.mu.Lock()
	f := d.running[key]
	fresh := f != nil && !f.slow(now)
	if f != nil {
		f.slowUntil = now.Add(slowHold)
	}
	d.mu.Unlock()
	if fresh {
		d.log.Info("a slow download no longer holds the line; the next one can start alongside",
			"anime", animeID, "episode", episode)
		d.Wake()
	}
}

func (d *Downloader) restorePaused(ctx context.Context) {
	if v, err := d.store.Setting(ctx, pausedSetting); err == nil && v == "true" {
		d.mu.Lock()
		d.paused = true
		d.mu.Unlock()
		d.log.Info("download queue is paused; resume it from Downloads")
	}
}

func (d *Downloader) Now(ctx context.Context, animeID int, epKey string) (bool, error) {
	if d == nil {
		return false, nil
	}
	moved, err := d.store.PrioritiseWaiting(ctx, animeID, epKey)
	if err != nil || !moved {
		return moved, err
	}
	d.unpauseWanted(ctx, animeID, epKey)
	d.force(animeID, epKey)
	return true, d.SetPaused(ctx, false)
}

func (d *Downloader) unpauseWanted(ctx context.Context, animeID int, epKey string) {
	rec, ok, err := d.store.TorrentForEpisode(ctx, animeID, epKey)
	if err != nil || !ok || d.prefetch == nil {
		return
	}
	if pins, err := d.store.QueuedPins(ctx, animeID); err == nil && pins[epKey] != "" && !strings.EqualFold(pins[epKey], rec.InfoHash) {
		return
	}
	d.prefetch.Unpause(ctx, rec)
	d.markUserPaused(rec.InfoHash, false)
	d.markUserPaused(FileKey(rec.InfoHash, rec.FileIndex), false)
}

func (d *Downloader) Restart(ctx context.Context, animeID int, epKey string) (bool, error) {
	if d == nil {
		return false, nil
	}
	if _, err := d.store.SetQueuedPaused(ctx, animeID, epKey, false); err != nil {
		return false, err
	}
	moved, err := d.store.Promote(ctx, animeID, epKey)
	if err != nil || !moved {
		return moved, err
	}
	d.mu.Lock()
	same := d.running[lineKey(animeID, epKey)]
	if same == nil || !same.counted(time.Now()) {
		d.forceLocked(animeID, epKey, false)
	}
	d.mu.Unlock()
	if same != nil {
		same.stop()
	}
	d.Wake()
	return true, nil
}

func (d *Downloader) Switch(ctx context.Context, animeID int, episodes []string, playing func(epKey string) bool) {
	if d == nil {
		return
	}
	for _, key := range episodes {
		if _, err := d.store.SetQueuedPaused(ctx, animeID, key, false); err != nil {
			d.log.Warn("resume a replaced download", "anime", animeID, "episode", key, "err", err)
		}
		if !playing(key) {
			d.StopEpisode(animeID, key)
		}
	}
	d.Wake()
}

type inFlight struct {
	animeID   int
	epKey     string
	stop      context.CancelFunc
	remove    context.CancelFunc
	ended     chan struct{}
	forced    bool
	along     bool
	slowUntil time.Time
	turn      int
}

func (f *inFlight) session() string {
	return lineKey(f.animeID, f.epKey)
}

func (f *inFlight) slow(now time.Time) bool {
	return now.Before(f.slowUntil)
}

func (f *inFlight) counted(now time.Time) bool {
	return !f.forced && !f.along && !f.slow(now)
}

func lineKey(animeID int, epKey string) string {
	return fmt.Sprintf("%d-%s", animeID, epKey)
}

func NewDownloader(s *store.Store, p *Prefetcher, prefs func(context.Context, int) score.Preferences, log *slog.Logger) *Downloader {
	d := &Downloader{
		store:    s,
		prefetch: p,
		prefs:    prefs,
		log:      log,
		wake:     make(chan struct{}, 1),
		watching: map[string]struct{}{},
		running:  map[string]*inFlight{},
		forced:   map[store.EpisodeRef]bool{},
	}
	if p != nil {
		p.WhenSlow(d.markSlow)
		p.RankLeads(d.leadRank)
		p.linePaused = d.Stopped
	}
	return d
}

func (d *Downloader) leadRank(ref store.EpisodeRef) int {
	d.mu.Lock()
	defer d.mu.Unlock()
	const step = 1 << 28
	f := d.running[lineKey(ref.AnimeID, ref.EpKey)]
	switch {
	case f == nil:
		return 3 * step
	case f.forced:
		return f.turn
	case f.along:
		return 2*step + f.turn
	}
	return step + f.turn
}

func (d *Downloader) LetsOthersGoOn(sessionID string) bool {
	if d == nil {
		return false
	}
	d.mu.Lock()
	defer d.mu.Unlock()
	_, through := d.through[transcode.BaseID(sessionID)]
	return through
}

func (d *Downloader) Hold(sessionID string) {
	if d == nil {
		return
	}
	d.mu.Lock()
	base := transcode.BaseID(sessionID)
	already := false
	for id := range d.watching {
		already = already || transcode.BaseID(id) == base
	}
	d.watching[sessionID] = struct{}{}
	_, through := d.through[base]
	if !through {
		open := map[string]bool{}
		for id := range d.watching {
			open[transcode.BaseID(id)] = true
		}
		maps.DeleteFunc(d.through, func(id string, _ struct{}) bool { return !open[id] })
	}
	var others []*inFlight
	for _, f := range d.running {
		if f.session() != base {
			others = append(others, f)
		}
	}
	d.mu.Unlock()

	if already || through || len(others) == 0 {
		return
	}
	d.log.Info("pausing the queue while an episode plays", "session", sessionID)
	for _, f := range others {
		f.stop()
	}
}

func (d *Downloader) Downloading(sessionID string) bool {
	if d == nil {
		return false
	}
	d.mu.Lock()
	defer d.mu.Unlock()
	_, ok := d.running[transcode.BaseID(sessionID)]
	return ok
}

func (d *Downloader) Release(sessionID string) {
	if d == nil {
		return
	}
	d.mu.Lock()
	delete(d.watching, sessionID)
	free := !d.holding()
	d.mu.Unlock()

	if free {
		d.Wake()
	}
}

func (d *Downloader) Held() bool { return d.held() }

func (d *Downloader) held() bool {
	if d == nil {
		return false
	}
	d.mu.Lock()
	defer d.mu.Unlock()
	return d.stopped() || d.holding()
}

func (d *Downloader) Wake() {
	if d == nil {
		return
	}
	select {
	case d.wake <- struct{}{}:
	default:
	}
}

var (
	queueIdle   = 30 * time.Second
	watchedIdle = 5 * time.Second

	queueStall = 10 * time.Minute

	queueRetries    = 2
	queueRetryDelay = 5 * time.Minute
)

var (
	quietRecheck = 10 * time.Second
	quietSlowest = time.Minute
	quietFor     = 12 * time.Hour
)

func (d *Downloader) Quiet(ctx context.Context) {
	if d == nil || d.prefetch == nil || d.prefetch.torrent == nil {
		return
	}
	d.restoreUserPaused(ctx)
	pending, err := d.quiet(ctx, nil)
	away := err != nil
	if away {
		d.log.Warn("quiet the torrent engine; it is tried again until the engine answers", "err", err)
	} else {
		d.startResumed(ctx)
		if len(pending) == 0 {
			return
		}
	}
	recheck, slowest, lasts := quietRecheck, quietSlowest, quietFor
	go func() {
		deadline := time.Now().Add(lasts)
		for away || time.Now().Before(deadline) {
			select {
			case <-ctx.Done():
				return
			case <-time.After(recheck):
			}
			still, err := d.quiet(ctx, pending)
			if err != nil {
				continue
			}
			recheck = min(recheck+recheck/10, slowest)
			if away {
				away, deadline = false, time.Now().Add(lasts)
				d.reconcile(ctx)
				d.startResumed(ctx)
			}
			if pending = still; len(pending) == 0 {
				return
			}
		}
	}()
}

func (d *Downloader) reconcile(ctx context.Context) {
	live, err := d.prefetch.torrent.Live(ctx)
	if err != nil {
		d.log.Warn("list torrents for reconcile", "err", err)
		return
	}
	matched, orphaned, err := d.store.ReconcileTorrents(ctx, live)
	if err != nil {
		d.log.Warn("reconcile torrents", "err", err)
		return
	}
	d.log.Info("torrents reconciled", "matched", matched, "orphaned", orphaned)
}

func (d *Downloader) startResumed(ctx context.Context) {
	resumed := d.store.HandResumed(ctx)
	if len(resumed) == 0 {
		return
	}
	live, err := d.prefetch.torrent.Live(ctx)
	if err != nil {
		return
	}
	rows, err := d.store.QueuedDownloads(ctx)
	if err != nil {
		return
	}
	inLine := map[string]bool{}
	for _, r := range rows {
		if rec, ok, err := d.store.TorrentForEpisode(ctx, r.AnimeID, r.EpKey); err == nil && ok {
			inLine[strings.ToLower(rec.InfoHash)] = true
		}
	}
	allPaused, _ := d.store.Setting(ctx, pausedSetting)
	for hash := range resumed {
		id, ok := live[hash]
		if !ok || inLine[hash] || d.userPausedHash(hash) {
			continue
		}
		if stats, err := d.prefetch.torrent.Stats(ctx, id); err != nil || stats.Finished || stats.State != "paused" {
			continue
		}
		if allPaused == "true" || d.Metered() {
			d.setAside([]string{hash})
			continue
		}
		if err := d.prefetch.torrent.Start(ctx, id); err != nil {
			d.log.Debug("go on with a download resumed by hand", "torrent", id, "err", err)
			continue
		}
		d.log.Info("a download resumed by hand goes on after the restart", "torrent", id)
	}
}

func (d *Downloader) quiet(ctx context.Context, only map[string]bool) (map[string]bool, error) {
	var started map[string]bool
	if prefs, err := d.store.Prefs(ctx, 0); err == nil && prefs.Bool("cache.prefetch_full") {
		if started, err = d.store.StartedTorrents(ctx); err != nil {
			d.log.Warn("list started downloads", "err", err)
		}
	}
	pinned := map[string]bool{}
	if entries, err := d.store.CacheEntries(ctx); err == nil {
		for _, e := range entries {
			if e.Pinned {
				pinned[strings.ToLower(e.InfoHash)] = true
			}
		}
	}
	resumed := d.store.HandResumed(ctx)
	allPaused, _ := d.store.Setting(ctx, pausedSetting)
	var loose []string
	keep := func(hash string) bool {
		if d.userPausedHash(hash) && !pinned[hash] {
			return false
		}
		if pinned[hash] || (only != nil && !only[hash]) {
			return true
		}
		wanted := started[hash] || resumed[strings.ToLower(hash)] || d.prefetch.Claimed(hash)
		if wanted && (allPaused == "true" || d.Metered()) {
			loose = append(loose, hash)
			return false
		}
		return wanted
	}
	defer func() { d.setAside(loose) }()

	paused, kept, checking, err := d.prefetch.torrent.PauseUnfinished(ctx, keep)
	if err != nil {
		return nil, err
	}
	if paused > 0 || only == nil && len(checking) > 0 {
		d.log.Info("part-downloaded torrents on startup",
			"paused", paused, "leftDownloading", kept, "stillChecking", len(checking))
	}
	still := map[string]bool{}
	for _, hash := range checking {
		if only == nil || only[hash] {
			still[hash] = true
		}
	}
	return still, nil
}

func (d *Downloader) Run(ctx context.Context) {
	if d == nil || d.prefetch == nil {
		return
	}

	if err := d.store.ResetActive(ctx); err != nil {
		d.log.Warn("reset download queue", "err", err)
	}
	d.restorePaused(ctx)
	d.restoreUserPaused(ctx)

	defer d.workers.Wait()
	for {
		d.releaseArrived(ctx)
		if n, err := d.store.DropFinishedPaused(ctx); err != nil && ctx.Err() == nil {
			d.log.Warn("drop paused episodes that finished", "err", err)
		} else if n > 0 {
			d.log.Info("paused episodes had downloaded already; taken out of the line", "episodes", n)
		}
		d.requeueStray(ctx)
		d.startPlanned(ctx, time.Now())
		if !d.Stopped() && d.engineAnswers(ctx) && d.roomy() {
			d.fill(ctx)
		}
		if ctx.Err() != nil {
			return
		}
		select {
		case <-ctx.Done():
			return
		case <-d.wake:
		case <-time.After(d.idle(ctx)):
		}
	}
}

func (d *Downloader) startPlanned(ctx context.Context, now time.Time) {
	started, err := d.store.StartLater(ctx, now)
	if err != nil && ctx.Err() == nil {
		d.log.Warn("start the downloads planned for now", "err", err)
	}
	for _, one := range started {
		d.unpauseWanted(ctx, one.AnimeID, one.EpKey)
	}
	if len(started) > 0 {
		d.log.Info("planned downloads are in the line now", "episodes", len(started))
	}
}

func (d *Downloader) requeueStray(ctx context.Context) {
	active, err := d.store.ActiveQueued(ctx)
	if err != nil {
		return
	}
	for _, ref := range active {
		d.mu.Lock()
		_, busy := d.running[lineKey(ref.AnimeID, ref.EpKey)]
		d.mu.Unlock()
		if busy {
			continue
		}
		if _, err := d.store.RequeueActive(ctx, ref.AnimeID, ref.EpKey); err != nil {
			d.log.Warn("put a download nothing works on back in line", "anime", ref.AnimeID, "episode", ref.EpKey, "err", err)
			continue
		}
		d.log.Info("a download was marked running with nothing working on it; it is back in line", "anime", ref.AnimeID, "episode", ref.EpKey)
	}
}

const (
	parallelSetting = "downloads.parallel"
	maxParallel     = 5
	slowExtra       = 4
)

func (d *Downloader) Parallel(ctx context.Context) int {
	if d == nil {
		return 1
	}
	prefs, err := d.store.Prefs(ctx, 0)
	if err != nil {
		return 1
	}
	return min(max(prefs.Int(parallelSetting), 1), maxParallel)
}

func (d *Downloader) fill(ctx context.Context) {
	limit := d.Parallel(ctx)
	for ctx.Err() == nil {
		next, how, ok := d.claim(ctx, limit)
		if !ok {
			return
		}
		d.launch(ctx, next, how)
	}
}

type startedAs int

const (
	inTurn startedAs = iota
	onPurpose
	alongside
)

func (d *Downloader) claim(ctx context.Context, limit int) (store.QueuedDownload, startedAs, bool) {
	d.mu.Lock()
	var wanted []store.EpisodeRef
	holding := d.holding()
	for ref, whileWatching := range d.forced {
		if holding && !whileWatching {
			continue
		}
		if _, busy := d.running[lineKey(ref.AnimeID, ref.EpKey)]; !busy {
			wanted = append(wanted, ref)
		}
	}
	counted, total, now := 0, len(d.running), time.Now()
	var slow []store.EpisodeRef
	for _, f := range d.running {
		if f.counted(now) {
			counted++
		} else if f.slow(now) {
			slow = append(slow, store.EpisodeRef{AnimeID: f.animeID, EpKey: f.epKey})
		}
	}
	d.mu.Unlock()

	for _, ref := range wanted {
		q, ok, err := d.store.ClaimQueued(ctx, ref.AnimeID, ref.EpKey)
		if err != nil {
			d.log.Warn("start a download now", "err", err)
			continue
		}
		if ok {
			return q, onPurpose, true
		}
		d.unforce(ref)
	}

	if holding || total >= limit+slowExtra || !d.roomForAnother() {
		return store.QueuedDownload{}, inTurn, false
	}
	packs := d.slowPacks(ctx, slow)
	if counted < limit {
		next, ok, err := d.store.NextQueued(ctx, packs...)
		if err != nil {
			d.log.Warn("read download queue", "err", err)
		}
		if err == nil && ok {
			return next, inTurn, true
		}
		return store.QueuedDownload{}, inTurn, false
	}
	if q, ok := d.rideAlong(ctx, packs); ok {
		return q, alongside, true
	}
	return store.QueuedDownload{}, inTurn, false
}

func (d *Downloader) slowPacks(ctx context.Context, slow []store.EpisodeRef) []string {
	var packs []string
	for _, ref := range slow {
		rec, ok, err := d.store.TorrentForEpisode(ctx, ref.AnimeID, ref.EpKey)
		if err != nil || !ok || slices.Contains(packs, rec.InfoHash) {
			continue
		}
		if d.prefetch.packed(ctx, rec) {
			packs = append(packs, rec.InfoHash)
		}
	}
	return packs
}

func (d *Downloader) unforce(ref store.EpisodeRef) {
	d.mu.Lock()
	delete(d.forced, ref)
	d.mu.Unlock()
}

func (d *Downloader) roomForAnother() bool {
	d.mu.Lock()
	n := len(d.running)
	d.mu.Unlock()
	if d.dir == "" || n == 0 {
		return true
	}
	free, _, err := freeSpace(d.dir)
	return err != nil || free >= MinFree*int64(n+1)
}

func (d *Downloader) rideAlong(ctx context.Context, slowPacks []string) (store.QueuedDownload, bool) {
	d.mu.Lock()
	running := d.runningLocked()
	d.mu.Unlock()
	var busy []string
	engineIDs := map[string]int{}
	for _, f := range running {
		rec, ok, err := d.store.TorrentForEpisode(ctx, f.animeID, f.epKey)
		if err == nil && ok && !slices.ContainsFunc(slowPacks, func(h string) bool { return strings.EqualFold(h, rec.InfoHash) }) {
			busy = append(busy, rec.InfoHash)
			engineIDs[strings.ToLower(rec.InfoHash)] = rec.EngineID
		}
	}
	included := map[string][]bool{}
	downloading := func(hash string, file int) bool {
		hash = strings.ToLower(hash)
		files, seen := included[hash]
		if !seen {
			files = d.prefetch.includedFiles(ctx, engineIDs[hash])
			included[hash] = files
		}
		return file >= 0 && file < len(files) && files[file]
	}
	q, ok, err := d.store.NextFromTorrents(ctx, busy, downloading)
	if err != nil {
		d.log.Warn("look for episodes of a torrent already downloading", "err", err)
	}
	return q, err == nil && ok
}

func (d *Downloader) launch(parent context.Context, next store.QueuedDownload, how startedAs) {
	ctx, cancel := context.WithCancelCause(parent)
	stop := func() { cancel(nil) }
	key := lineKey(next.AnimeID, next.EpKey)
	f := &inFlight{animeID: next.AnimeID, epKey: next.EpKey, stop: stop, remove: func() { cancel(errRemoved) }, ended: make(chan struct{})}
	ref := store.EpisodeRef{AnimeID: next.AnimeID, EpKey: next.EpKey}
	d.mu.Lock()
	whileWatching, asked := d.forced[ref]
	f.forced = how == onPurpose || asked
	f.along = how == alongside
	delete(d.forced, ref)
	if d.running == nil {
		d.running = map[string]*inFlight{}
	}
	d.turns++
	f.turn = d.turns
	d.running[key] = f
	if d.stopped() || (d.holding() && !whileWatching) {
		stop()
	}
	d.mu.Unlock()

	d.workers.Add(1)
	go func() {
		defer d.workers.Done()
		defer close(f.ended)
		defer stop()
		d.work(parent, ctx, next, func() bool {
			d.mu.Lock()
			defer d.mu.Unlock()
			return d.running[key] != f
		})
		d.mu.Lock()
		if d.running[key] == f {
			delete(d.running, key)
		}
		d.mu.Unlock()
		d.Wake()
	}()
}

func (d *Downloader) idle(ctx context.Context) time.Duration {
	wait := queueIdle
	if d.Watching() {
		wait = watchedIdle
	}
	d.mu.Lock()
	if !d.engineGone.IsZero() {
		wait = min(wait, engineRecheck)
	}
	d.mu.Unlock()
	at, ok, err := d.store.NextRetry(ctx)
	if err != nil || !ok {
		return wait
	}
	return max(time.Millisecond, min(wait, time.Until(at)))
}

func swarmFailure(err error) bool {
	var stall *torrent.StallError
	var some someSitesSilent
	return errors.Is(err, ErrSeedersSilent) || errors.Is(err, torrent.ErrNoFileList) || errors.As(err, &stall) || errors.As(err, &some)
}

type someSitesSilent struct{ error }

func (e someSitesSilent) Unwrap() error { return e.error }

func describe(err error) error {
	var stall *torrent.StallError
	switch {
	case errors.As(err, &stall) && stall.Cause != "":
		return fmt.Errorf("%s; %.0f%% is on disk", stall.Cause, stall.Percent)
	case errors.As(err, &stall):
		minutes := max(1, int(stall.Quiet.Round(time.Minute).Minutes()))
		return fmt.Errorf("no peers sent anything for %d minute%s; %.0f%% is on disk",
			minutes, plural(minutes), stall.Percent)
	case errors.Is(err, ErrSeedersSilent):
		return ErrSeedersSilent
	case errors.Is(err, torrent.ErrNoFileList):
		return torrent.ErrNoFileList
	}
	return err
}

func plural(n int) string {
	if n == 1 {
		return ""
	}
	return "s"
}

var errRemoved = errors.New("removed from the queue")

func (d *Downloader) Cancel(ctx context.Context, animeID int, epKey string) (int, error) {
	if d == nil {
		return 0, nil
	}

	hits := d.matching(animeID, epKey)
	rowed := map[string]bool{}
	if len(hits) > 0 {
		if rows, err := d.store.QueuedDownloads(ctx); err == nil {
			for _, r := range rows {
				rowed[lineKey(r.AnimeID, r.EpKey)] = true
			}
		}
	}

	removed, err := d.store.Dequeue(ctx, animeID, epKey)
	if err != nil {
		return 0, err
	}

	for _, f := range d.matching(animeID, epKey) {
		if f.remove != nil {
			f.remove()
		} else {
			f.stop()
		}
		if !rowed[f.session()] {
			removed++
		}
	}
	return removed, nil
}

func (d *Downloader) matching(animeID int, epKey string) []*inFlight {
	d.mu.Lock()
	defer d.mu.Unlock()
	var out []*inFlight
	for _, f := range d.running {
		if f.animeID == animeID && (epKey == "" || f.epKey == epKey) {
			out = append(out, f)
		}
	}
	return out
}

func (d *Downloader) SetUserPaused(hash string, paused bool) {
	if d == nil {
		return
	}
	d.markUserPaused(hash, paused)
	if err := d.store.SetHandPaused(context.Background(), hash, paused); err != nil {
		d.log.Warn("remember a download paused by hand", "err", err)
	}
	if !paused {
		d.Wake()
	}
}

func (d *Downloader) PauseEpisode(ctx context.Context, animeID int, epKey string, paused bool) (bool, error) {
	if d == nil {
		return false, nil
	}
	changed, err := d.store.SetQueuedPaused(ctx, animeID, epKey, paused)
	if err != nil {
		return false, err
	}
	if paused {
		d.StopEpisode(animeID, epKey)
		return changed, nil
	}
	d.unpauseWanted(ctx, animeID, epKey)
	d.Wake()
	return changed, nil
}

func (d *Downloader) Move(ctx context.Context, animeID int, epKey, to string) (bool, error) {
	if d == nil {
		return false, nil
	}
	moved, err := d.store.MoveQueued(ctx, animeID, epKey, to)
	if moved {
		d.Wake()
	}
	return moved, err
}

func (d *Downloader) MoveNear(ctx context.Context, animeID int, epKey string, targetAnime int, targetEp string, after bool) (bool, error) {
	if d == nil {
		return false, nil
	}
	moved, err := d.store.MoveQueuedNear(ctx, animeID, epKey, targetAnime, targetEp, after)
	if moved {
		d.Wake()
	}
	return moved, err
}

func (d *Downloader) StopEpisode(animeID int, epKey string) {
	if d == nil {
		return
	}
	for _, f := range d.matching(animeID, epKey) {
		f.stop()
	}
}

func (d *Downloader) markUserPaused(hash string, paused bool) {
	d.mu.Lock()
	if d.userPaused == nil {
		d.userPaused = map[string]bool{}
	}
	if paused {
		d.userPaused[strings.ToLower(hash)] = true
	} else {
		delete(d.userPaused, strings.ToLower(hash))
	}
	d.mu.Unlock()
	if paused {
		if err := d.store.SetHandResumed(context.Background(), hash, false); err != nil {
			d.log.Debug("forget a hand resume", "err", err)
		}
	}
	if d.prefetch != nil {
		d.prefetch.SetUserPaused(hash, paused)
	}
}

func (d *Downloader) restoreUserPaused(ctx context.Context) {
	d.PruneHandPaused(ctx)
	hashes, err := d.store.HandPaused(ctx)
	if err != nil {
		d.log.Warn("read downloads paused by hand", "err", err)
		return
	}
	for _, h := range hashes {
		d.markUserPaused(h, true)
	}
}

func (d *Downloader) PruneHandPaused(ctx context.Context) {
	if d == nil {
		return
	}
	keys, err := d.store.HandPaused(ctx)
	if err != nil || len(keys) == 0 {
		return
	}
	known, err := d.store.KnownTorrents(ctx)
	if err != nil {
		return
	}
	for _, k := range keys {
		hash, _, _ := strings.Cut(k, "/")
		if !known[hash] {
			d.forgetPause(ctx, k)
		}
	}
}

func (d *Downloader) forgetPause(ctx context.Context, key string) {
	d.markUserPaused(key, false)
	if err := d.store.SetHandPaused(ctx, key, false); err != nil {
		d.log.Warn("forget a pause by hand", "err", err)
	}
}

func (d *Downloader) Forget(ctx context.Context, hash string, fileIndex int, episodes []store.EpisodeRef) {
	if d == nil {
		return
	}
	other := map[string]bool{}
	if rows, err := d.store.QueuedDownloads(ctx); err == nil {
		for _, r := range rows {
			if r.InfoHash != "" && !strings.EqualFold(r.InfoHash, hash) {
				other[lineKey(r.AnimeID, r.EpKey)] = true
			}
		}
	}
	for _, e := range episodes {
		if other[lineKey(e.AnimeID, e.EpKey)] {
			continue
		}
		if _, err := d.Cancel(ctx, e.AnimeID, e.EpKey); err != nil {
			d.log.Warn("drop a removed episode from the queue", "err", err)
		}
	}
	if fileIndex >= 0 {
		d.forgetPause(ctx, FileKey(hash, fileIndex))
		return
	}
	keys, _ := d.store.HandPaused(ctx)
	for _, k := range keys {
		if k == strings.ToLower(hash) || strings.HasPrefix(k, strings.ToLower(hash)+"/") {
			d.forgetPause(ctx, k)
		}
	}
}

func (d *Downloader) PausedByHand(key string) bool {
	if d == nil {
		return false
	}
	return d.userPausedHash(key)
}

func (d *Downloader) userPausedHash(hash string) bool {
	if d.prefetch != nil {
		return d.prefetch.pausedByUser(hash)
	}
	d.mu.Lock()
	defer d.mu.Unlock()
	return d.userPaused[strings.ToLower(hash)]
}

func (d *Downloader) pausedByUser(ctx context.Context, animeID int, ep string) bool {
	rec, ok, err := d.store.TorrentForEpisode(ctx, animeID, ep)
	if err != nil || !ok {
		return false
	}
	return d.userPausedHash(rec.InfoHash)
}

func (d *Downloader) work(parent, ctx context.Context, next store.QueuedDownload, replaced func() bool) {
	d.log.Info("downloading queued episode",
		"anime", next.AnimeID, "episode", next.Episode)

	if after, ok, err := d.store.PeekQueued(parent); err == nil && ok && after.InfoHash == "" {
		d.prefetch.Ahead(after.AnimeID, after.Episode, after.Season, d.prefs(parent, after.AnimeID))
	}

	err := d.prefetch.DownloadRelease(ctx, next.AnimeID, next.Episode, next.Season, d.prefs(parent, next.AnimeID), queueStall, next.InfoHash)

	switch {
	case parent.Err() != nil:
		return

	case ctx.Err() != nil && parent.Err() == nil:
		if replaced() {
			return
		}
		d.prefetch.standDown(parent, next.AnimeID, next.Episode)
		requeued, err := d.store.RequeueActive(parent, next.AnimeID, next.EpKey)
		if err != nil {
			d.log.Warn("requeue held download", "err", err)
		}
		if requeued {
			d.log.Info("queue stood down, episode back in line",
				"anime", next.AnimeID, "episode", next.Episode)
		} else {
			d.log.Info("queued download stopped",
				"anime", next.AnimeID, "episode", next.Episode)
		}
		return

	case errors.Is(err, errReleasePaused), errors.Is(err, errEpisodePaused):
		d.log.Info("queued episode stays paused in its place: it was paused from the downloads list",
			"anime", next.AnimeID, "episode", next.Episode)
		if _, err := d.store.SetQueuedPaused(parent, next.AnimeID, next.EpKey, true); err != nil {
			d.log.Warn("keep a paused episode in line", "err", err)
		}
		return

	case errors.Is(err, torrent.ErrPaused):
		if !d.pausedByUser(parent, next.AnimeID, next.EpKey) {
			if _, err := d.store.RequeueActive(parent, next.AnimeID, next.EpKey); err != nil {
				d.log.Warn("requeue paused download", "err", err)
			}
			return
		}
		d.log.Info("queued download paused; it keeps its place in line",
			"anime", next.AnimeID, "episode", next.Episode)
		if _, err := d.store.SetQueuedPaused(parent, next.AnimeID, next.EpKey, true); err != nil {
			d.log.Warn("keep a paused episode in line", "err", err)
		}
		return

	case d.waitOut(parent, next, err):
		return

	case err != nil && swarmFailure(err) && next.Attempts < queueRetries:
		wait := queueRetryDelay * time.Duration(next.Attempts+1)
		d.log.Info("the swarm gave nothing; trying again later",
			"anime", next.AnimeID, "episode", next.Episode, "in", wait, "reason", err)
		if err := d.store.Defer(parent, next.AnimeID, next.EpKey, describe(err), time.Now().Add(wait)); err != nil {
			d.log.Warn("defer queued download", "err", err)
		}
		return

	case err != nil:
		d.log.Warn("queued download failed",
			"anime", next.AnimeID, "episode", next.Episode, "err", err)
		err = describe(err)
		if next.Attempts > 0 {
			err = fmt.Errorf("gave up after %d tries: %w", next.Attempts+1, err)
		}
	}

	if err := d.store.FinishQueued(parent, next.AnimeID, next.EpKey, next.InfoHash, err); err != nil {
		d.log.Warn("finish queued download", "err", err)
	}
}
