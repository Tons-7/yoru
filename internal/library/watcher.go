package library

import (
	"cmp"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"log/slog"
	"maps"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"

	"yoru/internal/parse"
	"yoru/internal/score"
	"yoru/internal/store"
)

type Watcher struct {
	store  *store.Store
	finder *Finder
	queue  *Downloader
	log    *slog.Logger

	waitMu     sync.Mutex
	waiting    map[[2]int]time.Time
	lookedAt   map[[2]int]time.Time
	searchedAt map[[2]int]time.Time
}

func (w *Watcher) searched(animeID, episode int) {
	w.waitMu.Lock()
	defer w.waitMu.Unlock()
	if w.searchedAt == nil {
		w.searchedAt = map[[2]int]time.Time{}
	}
	w.searchedAt[[2]int{animeID, episode}] = time.Now()
}

func (w *Watcher) CheckedAt(animeID, episode int) (time.Time, bool) {
	w.waitMu.Lock()
	defer w.waitMu.Unlock()
	at, ok := w.searchedAt[[2]int{animeID, episode}]
	return at, ok
}

const searchedFor = 7 * 24 * time.Hour

func (w *Watcher) pruneSearched(follows []store.Follow) {
	followed := map[int]bool{}
	for _, f := range follows {
		followed[f.AnimeID] = true
	}
	w.waitMu.Lock()
	defer w.waitMu.Unlock()
	for key, at := range w.searchedAt {
		if !followed[key[0]] || time.Since(at) > searchedFor {
			delete(w.searchedAt, key)
		}
	}
}

type Coverage struct {
	Latest, Progress, Episodes, First, Wanted int
	Auto, Over                                bool
}

func (c Coverage) wantedOut() bool {
	return c.Wanted > 0 && (c.Wanted <= c.Latest || c.Over && (c.Episodes <= 0 || c.Wanted <= c.Episodes))
}

func (c Coverage) inWindow() bool {
	return c.Latest > c.Progress && (c.Episodes <= 0 || c.Latest <= c.Episodes)
}

func (c Coverage) catchUpFrom() int {
	switch {
	case c.Progress == 0 && cmp.Or(c.First, c.Latest) <= premiereSpan:
		return 1
	case c.First == 0:
		return c.Latest
	}
	return max(c.Progress, c.First) + 1
}

func (c Coverage) catchesUp(episode int) bool {
	return c.Auto && episode >= c.catchUpFrom() && episode < c.Latest && c.Latest <= c.Progress+maxBacklog
}

func (c Coverage) Searches(episode int) bool {
	if c.Wanted > 0 && episode == c.Wanted {
		return c.wantedOut()
	}
	return c.inWindow() && (episode == c.Latest || c.catchesUp(episode))
}

func (w *Watcher) LooksFor(ctx context.Context, animeID, episode int, c Coverage) bool {
	return c.Searches(episode) &&
		(episode == c.Latest || episode == c.Wanted || !w.store.SkipsEpisode(ctx, animeID, episode))
}

func (w *Watcher) Coverage(ctx context.Context) map[int]Coverage {
	out := map[int]Coverage{}
	global, err := w.store.Prefs(ctx, 0)
	if err != nil {
		return out
	}
	rows, err := w.store.WatchRows(ctx)
	if err != nil {
		w.log.Warn("release watch coverage", "err", err)
		return out
	}
	flag := func(own, key string) bool {
		if own != "" {
			return own == "true"
		}
		return global.Bool(key)
	}
	now := time.Now().Unix()
	airings := w.airings(ctx)
	for _, r := range rows {
		auto := flag(r.Auto, "autodownload.enabled")
		wanted, _ := strconv.Atoi(r.Want)
		latest, _ := latestOut(r.Follow, r.First, airings, now)
		_, over := r.Ended(now)
		out[r.AnimeID] = Coverage{
			Latest: latest, Progress: r.Progress, Episodes: r.Episodes, First: r.First, Wanted: wanted, Auto: auto, Over: over,
		}
	}
	return out
}

const (
	airingsSetting = "airing.last"

	premiereSpan = 3

	day        = 24 * time.Hour
	airingKept = 14 * day
	endedKept  = 60 * day
	filmKept   = 365 * day
	dubsKept   = 8 * 7 * day
)

type airDate struct {
	Episode int   `json:"episode"`
	At      int64 `json:"at"`
}

func (w *Watcher) airings(ctx context.Context) map[int]airDate {
	out := map[int]airDate{}
	if v, err := w.store.Setting(ctx, airingsSetting); err == nil && v != "" {
		json.Unmarshal([]byte(v), &out)
	}
	return out
}

func (w *Watcher) noteAirings(ctx context.Context, follows []store.Follow, now int64) map[int]airDate {
	was, out := w.airings(ctx), map[int]airDate{}
	for _, f := range follows {
		a, known := was[f.AnimeID]
		switch {
		case f.NextEpisode > 0 && f.NextAiringAt > 0:
			out[f.AnimeID] = airDate{Episode: f.NextEpisode, At: f.NextAiringAt}
		case known && f.NextEpisode == 0 && a.At <= now && now-a.At < int64(airingKept.Seconds()):
			out[f.AnimeID] = a
		}
	}
	if maps.Equal(was, out) {
		return out
	}
	b, err := json.Marshal(out)
	if err == nil {
		err = w.store.SetSetting(ctx, airingsSetting, string(b))
	}
	if err != nil {
		w.log.Warn("remember when episodes air", "err", err)
	}
	return out
}

func latestOut(f store.Follow, first int, airings map[int]airDate, now int64) (latest int, slowly bool) {
	if n := f.Latest(now); n > 0 || f.NextEpisode > 0 {
		return n, false
	}
	if a, ok := airings[f.AnimeID]; ok && a.At <= now && now-a.At < int64(airingKept.Seconds()) {
		return a.Episode, false
	}
	since, over := f.Ended(now)
	switch {
	case !over:
	case first > 0 && since < endedKept:
		return f.Episodes, true
	case f.Episodes == 1 && f.FollowedAt > 0 && f.FollowedAt <= now-int64((since-7*day).Seconds()) && since < filmKept:
		return 1, true
	}
	return 0, false
}

var (
	recheckWanted = 6 * time.Hour
	recheckFailed = time.Hour
)

func (w *Watcher) waitingFor(animeID, episode int) bool {
	w.waitMu.Lock()
	defer w.waitMu.Unlock()
	at, ok := w.waiting[[2]int{animeID, episode}]
	return ok && time.Since(at) < recheckWanted
}

func (w *Watcher) setWaiting(animeID, episode int, waiting bool) {
	w.waitMu.Lock()
	defer w.waitMu.Unlock()
	key := [2]int{animeID, episode}
	if !waiting {
		delete(w.waiting, key)
		return
	}
	if w.waiting == nil {
		w.waiting = map[[2]int]time.Time{}
	}
	w.waiting[key] = time.Now()
}

func (w *Watcher) RulesChanged() {
	w.waitMu.Lock()
	defer w.waitMu.Unlock()
	clear(w.waiting)
}

func (w *Watcher) EndStoppedWaits(ctx context.Context) {
	follows, err := w.store.Follows(ctx)
	if err != nil {
		w.log.Warn("end release waits", "err", err)
		return
	}
	w.dropOrphanWaits(ctx, follows)
}

func (w *Watcher) shortenWait(animeID, episode int) {
	w.waitMu.Lock()
	defer w.waitMu.Unlock()
	w.waiting[[2]int{animeID, episode}] = time.Now().Add(recheckFailed - recheckWanted)
}

func NewWatcher(s *store.Store, f *Finder, log *slog.Logger) *Watcher {
	return &Watcher{store: s, finder: f, log: log}
}

func (w *Watcher) WithDownloader(d *Downloader) *Watcher { w.queue = d; return w }

type WatchReport struct {
	Checked    int `json:"checked"`
	Found      int `json:"found"`
	Notified   int `json:"notified"`
	Downloaded int `json:"downloaded"`

	answered int
	failed   error
}

func (w *Watcher) search(ctx context.Context, animeID, episode int, prefs scorePrefs, rep *WatchReport) (Candidates, error) {
	found, err := w.finder.Find(ctx, Request{AnimeID: animeID, Episode: episode, Prefs: prefs, Background: true})
	if rep == nil {
		return found, err
	}
	if _, down := errors.AsType[searchFailed](err); down {
		rep.failed = err
	} else if err == nil {
		rep.answered++
	}
	return found, err
}

func (w *Watcher) Poll(ctx context.Context) (WatchReport, error) {
	var rep WatchReport

	prefs, err := w.store.Prefs(ctx, 0)
	if err != nil {
		return rep, err
	}
	notifyOn := prefs.Bool("notify.enabled")
	want := audioFilter(prefs.String("notify.releases"))

	follows, err := w.store.Follows(ctx)
	if err != nil {
		return rep, err
	}
	w.announceDelays(ctx, follows, notifyOn, &rep)
	known := w.airings(ctx)
	airings := w.noteAirings(ctx, follows, time.Now().Unix())
	dubs := prefs.String("notify.releases") == "dub"

	for _, f := range follows {
		auto := w.autoDownload(ctx, f.AnimeID)
		notifyOn, wanted := notifyOn, 0
		if p, err := w.store.Prefs(ctx, f.AnimeID); err == nil {
			notifyOn, wanted = p.Bool("notify.enabled"), p.Int("autodownload.want")
		}
		rep.Checked++

		now := time.Now().Unix()
		first := w.store.FirstRecorded(ctx, f.AnimeID)
		latest, slowly := latestOut(f, first, airings, now)
		_, over := f.Ended(now)
		c := Coverage{Latest: latest, Progress: f.Progress, Episodes: f.Episodes, Wanted: wanted, Auto: auto, Over: over}
		if auto {
			w.settle(ctx, f, latest, &rep)
		}
		if late := wanted > latest; c.wantedOut() && (!late || !w.waitingFor(f.AnimeID, wanted)) {
			answered := w.fetchWanted(ctx, f.AnimeID, wanted, f.Progress, notifyOn, want, &rep)
			if late && !w.store.EpisodeFetched(ctx, f.AnimeID, wanted) {
				w.lookLater(f.AnimeID, wanted, answered)
			}
		}
		if dubs && notifyOn {
			w.lookForDubs(ctx, f, latest, want, &rep)
		}
		if !c.inWindow() {
			continue
		}
		fresh := news{since: alertsSince(f, first, latest, known), from: w.firstUnheard(ctx, f, latest)}
		if auto {
			w.catchUp(ctx, f.AnimeID, c, want, &rep)
		}
		if seen, _ := w.store.AlreadyNotified(ctx, "", f.AnimeID, latest); seen || w.waitingFor(f.AnimeID, latest) {
			continue
		}
		answered := w.check(ctx, f.AnimeID, latest, notifyOn, auto && !w.store.SkipsEpisode(ctx, f.AnimeID, latest), want, fresh, &rep)
		if slowly && !w.store.EpisodeFetched(ctx, f.AnimeID, latest) {
			w.lookLater(f.AnimeID, latest, answered)
		}
	}
	w.dropOrphanWaits(ctx, follows)
	w.pruneSearched(follows)
	if rep.answered == 0 && rep.failed != nil {
		return rep, rep.failed
	}
	return rep, nil
}

const oldNews = 2 * day

type news struct {
	since time.Time
	from  int
}

func alertsSince(f store.Follow, first, latest int, known map[int]airDate) time.Time {
	if a, ok := known[f.AnimeID]; ok && (first > 0 || a.Episode <= latest) {
		return time.Time{}
	}
	since := time.Now().Add(-oldNews)
	if followed := time.Unix(f.FollowedAt, 0); f.FollowedAt > 0 && followed.Before(since) {
		return followed
	}
	return since
}

func (w *Watcher) firstUnheard(ctx context.Context, f store.Follow, latest int) int {
	ep := latest
	for ep-1 > f.Progress && ep-1 > latest-premiereSpan && !w.store.EpisodeFetched(ctx, f.AnimeID, ep-1) {
		ep--
	}
	return ep
}

func (w *Watcher) watching(ctx context.Context, animeID, episode int, want func(parse.Release) bool) bool {
	if at, _ := w.store.PlayedAt(ctx, animeID, epKey(episode)); at == 0 {
		return false
	}
	taken, ok, err := w.store.TorrentForEpisode(ctx, animeID, epKey(episode))
	return err != nil || !ok || want(parse.Parse(taken.Name))
}

func firstWanted(ranked []score.Result, airs int64, want func(parse.Release) bool) (best *score.Result, out time.Time) {
	for i := range ranked {
		r := &ranked[i]
		if !r.AutoPick || !r.Confirmed || packedBefore(*r, airs) || !want(r.Release) {
			continue
		}
		best = cmp.Or(best, r)
		if at := r.Torrent.Published; !at.IsZero() && (out.IsZero() || at.Before(out)) {
			out = at
		}
	}
	return best, out
}

func (w *Watcher) outWith(ctx context.Context, animeID, episode, from int, out time.Time, want func(parse.Release) bool, rep *WatchReport) map[int]*score.Result {
	with := map[int]*score.Result{}
	if from == 0 || out.IsZero() {
		return with
	}
	for ep := episode - 1; ep >= from && !w.watching(ctx, animeID, ep, want); ep-- {
		ranked, _ := w.find(ctx, animeID, ep, w.prefsFor(ctx, animeID), rep)
		best, at := firstWanted(ranked, 0, want)
		if best == nil || at.IsZero() || out.Sub(at).Abs() > day {
			break
		}
		with[ep] = best
	}
	return with
}

func (w *Watcher) lookLater(animeID, episode int, answered bool) {
	w.setWaiting(animeID, episode, true)
	if !answered {
		w.shortenWait(animeID, episode)
	}
}

const dubsPerPoll = 4

func (w *Watcher) lookForDubs(ctx context.Context, f store.Follow, latest int, want func(parse.Release) bool, rep *WatchReport) {
	episodes, err := w.store.DubMissing(ctx, f.AnimeID, f.Progress, time.Now().Add(-dubsKept))
	if err != nil {
		w.log.Warn("episodes still without a dub", "anime", f.AnimeID, "err", err)
		return
	}
	tried := 0
	for _, ep := range episodes {
		if tried >= dubsPerPoll {
			return
		}
		if ep == latest || w.waitingFor(f.AnimeID, ep) {
			continue
		}
		tried++
		if !w.check(ctx, f.AnimeID, ep, true, false, want, news{}, rep) {
			w.lookLater(f.AnimeID, ep, false)
		}
	}
}

func (w *Watcher) fetchWanted(ctx context.Context, animeID, episode, progress int, notifyOn bool, want func(parse.Release) bool, rep *WatchReport) (answered bool) {
	forget := func() { w.store.SetAnimePref(ctx, animeID, "autodownload.want", "") }
	answered = true
	switch {
	case episode <= progress || w.store.HeldEpisode(ctx, animeID, episode):
		forget()
	case !w.store.EpisodeFetched(ctx, animeID, episode):
		answered = w.check(ctx, animeID, episode, notifyOn, true, want, news{}, rep)
		if w.store.EpisodeFetched(ctx, animeID, episode) {
			forget()
		}
	default:
		if w.download(ctx, animeID, episode, nil) {
			rep.Downloaded++
			forget()
		}
	}
	return answered
}

func (w *Watcher) dropOrphanWaits(ctx context.Context, follows []store.Follow) {
	waits, err := w.store.Waits(ctx, 0)
	if err != nil || len(waits) == 0 {
		return
	}
	followed := map[int]bool{}
	for _, f := range follows {
		followed[f.AnimeID] = true
	}
	for _, h := range waits {
		if !followed[h.AnimeID] || !w.autoDownload(ctx, h.AnimeID) {
			w.store.EndWait(ctx, h.AnimeID, h.Episode)
		}
	}
}

func (w *Watcher) announceDelays(ctx context.Context, follows []store.Follow, notifyOn bool, rep *WatchReport) {
	delays, err := w.store.UnannouncedDelays(ctx)
	if err != nil || len(delays) == 0 {
		return
	}
	followed := map[int]bool{}
	for _, f := range follows {
		followed[f.AnimeID] = true
	}
	for _, d := range delays {
		on := notifyOn
		if p, err := w.store.Prefs(ctx, d.AnimeID); err == nil {
			on = p.Bool("notify.enabled")
		}
		if followed[d.AnimeID] && on {
			body := "No new date yet"
			payload := map[string]any{"wasAt": d.WasAt}
			if d.NowAt != nil {
				body = "A new date is set"
				payload["nowAt"] = *d.NowAt
			}
			animeID, episode := d.AnimeID, d.Episode
			if err := w.store.CorrectDelayAlerts(ctx, animeID, episode, body, d.NowAt); err != nil {
				w.log.Warn("correct earlier delay alerts", "anime", animeID, "err", err)
			}
			if _, err := w.store.AddNotification(ctx, store.Notification{
				Kind: store.NotifyDelay, AnimeID: &animeID, Episode: &episode,
				Title: fmt.Sprintf("%s · Episode %d delayed", cmp.Or(w.store.ShownTitle(ctx, animeID), "A show you follow"), episode),
				Body:  body, Payload: payload,
			}); err != nil {
				w.log.Warn("announce delay", "anime", d.AnimeID, "err", err)
				continue
			}
			rep.Notified++
		}
		if err := w.store.MarkDelayAnnounced(ctx, d.AnimeID, d.Episode); err != nil {
			w.log.Warn("mark delay", "anime", d.AnimeID, "err", err)
		}
	}
}

const maxBacklog = 200

const catchUpPerPoll = 4

func (w *Watcher) catchUp(ctx context.Context, animeID int, c Coverage, want func(parse.Release) bool, rep *WatchReport) {
	c.First = w.store.FirstRecorded(ctx, animeID)
	tried := 0
	for ep := c.catchUpFrom(); c.catchesUp(ep) && tried < catchUpPerPoll; ep++ {
		if w.store.EpisodeFetched(ctx, animeID, ep) || w.waitingFor(animeID, ep) || w.store.HeldEpisode(ctx, animeID, ep) ||
			w.store.SkipsEpisode(ctx, animeID, ep) {
			continue
		}
		tried++
		answered := w.check(ctx, animeID, ep, false, true, want, news{}, rep)
		if !w.store.EpisodeFetched(ctx, animeID, ep) {
			w.lookLater(animeID, ep, answered)
		}
	}
}

func (w *Watcher) check(ctx context.Context, animeID, episode int, notifyOn, auto bool, want func(parse.Release) bool, fresh news, rep *WatchReport) (answered bool) {
	found, err := w.search(ctx, animeID, episode, w.prefsFor(ctx, animeID), rep)
	if err != nil {
		w.log.Warn("watch poll", "anime", animeID, "episode", episode, "err", err)
		return false
	}

	airs := w.store.AirsAt(ctx, animeID, episode)
	told, _ := w.store.AlreadyNotified(ctx, "", animeID, episode)
	var announce, fetch *score.Result
	var out time.Time
	if notifyOn && !told {
		announce, out = firstWanted(found.Results, airs, want)
	}
	for i := range found.Results {
		r := &found.Results[i]
		if !r.AutoPick || !r.Confirmed || packedBefore(*r, airs) {
			continue
		}
		if seen, _ := w.store.AlreadyNotified(ctx, r.Torrent.InfoHash, animeID, episode); !seen && fetch == nil {
			fetch = r
		}
	}
	if fetch == nil && announce == nil && found.Problem != "" {
		return false
	}
	w.searched(animeID, episode)
	if fetch == nil && announce == nil {
		if w.store.EpisodeFetched(ctx, animeID, episode) {
			w.setWaiting(animeID, episode, true)
		}
		return true
	}
	rep.Found++
	if auto && fetch != nil && !w.store.EpisodeFetched(ctx, animeID, episode) && !w.holding(ctx, animeID, episode, *fetch) {
		if w.download(ctx, animeID, episode, nil) {
			rep.Downloaded++
		} else if w.queue != nil {
			return false
		}
	}

	quiet := fetch
	if announce != nil && (!out.IsZero() && out.Before(fresh.since) || w.watching(ctx, animeID, episode, want)) {
		notifyOn, quiet = false, announce
	}
	switch {
	case !notifyOn:
		if err := w.store.RecordNotified(ctx, quiet.Torrent.InfoHash, animeID, episode); err != nil {
			w.log.Warn("record release", "err", err)
		}
	case announce == nil:
		if err := w.store.RecordFetched(ctx, fetch.Torrent.InfoHash, animeID, episode); err != nil {
			w.log.Warn("record release", "err", err)
		}
		w.setWaiting(animeID, episode, true)
	default:
		w.setWaiting(animeID, episode, false)
		with := w.outWith(ctx, animeID, episode, fresh.from, out, want, rep)
		if err := w.notify(ctx, animeID, episode, announce, with, auto); err != nil {
			w.log.Warn("notify", "err", err)
		} else {
			rep.Notified++
		}
	}
	return true
}

func (w *Watcher) asked(ctx context.Context, animeID int) int {
	p, err := w.store.Prefs(ctx, animeID)
	if err != nil {
		return 0
	}
	return p.Int("autodownload.want")
}

func (w *Watcher) waitFor(ctx context.Context, animeID int) time.Duration {
	p, err := w.store.Prefs(ctx, animeID)
	if err != nil {
		return 0
	}
	return time.Duration(max(0, p.Int64("autodownload.wait_hours"))) * time.Hour
}

func (w *Watcher) holding(ctx context.Context, animeID, episode int, best score.Result) bool {
	wait := w.waitFor(ctx, animeID)
	if wait == 0 || !w.autoDownload(ctx, animeID) || w.asked(ctx, animeID) == episode ||
		score.Ideal(best, w.prefsFor(ctx, animeID)) {
		return false
	}
	since, err := w.store.WaitSince(ctx, animeID, episode)
	if err != nil {
		w.log.Warn("hold for a better release", "anime", animeID, "episode", episode, "err", err)
		return false
	}
	if time.Since(since) >= wait {
		w.store.EndWait(ctx, animeID, episode)
		return false
	}
	return true
}

const (
	lookAgainFor   = 48 * time.Hour
	lookAgainEvery = 6 * time.Hour
)

func (w *Watcher) settle(ctx context.Context, f store.Follow, latest int, rep *WatchReport) {
	prefs := w.prefsFor(ctx, f.AnimeID)
	wait := w.waitFor(ctx, f.AnimeID)
	waits, err := w.store.Waits(ctx, f.AnimeID)
	if err != nil {
		w.log.Warn("read release waits", "anime", f.AnimeID, "err", err)
	}
	held := map[int]bool{}
	for _, h := range waits {
		held[h.Episode] = true
		if h.Episode <= f.Progress || w.store.HeldEpisode(ctx, f.AnimeID, h.Episode) || w.store.SkipsEpisode(ctx, f.AnimeID, h.Episode) {
			w.store.EndWait(ctx, f.AnimeID, h.Episode)
			continue
		}
		ranked, _ := w.find(ctx, f.AnimeID, h.Episode, prefs, rep)
		best := firstConfirmed(ranked)
		over := time.Since(h.FirstSeen) >= wait
		if !over && (best == nil || !score.Ideal(*best, prefs)) {
			continue
		}
		if w.download(ctx, f.AnimeID, h.Episode, nil) {
			rep.Downloaded++
		} else if w.queue != nil {
			continue
		}
		w.store.EndWait(ctx, f.AnimeID, h.Episode)
	}

	failed := map[int]bool{}
	if rows, err := w.store.QueuedDownloads(ctx); err == nil {
		for _, q := range rows {
			failed[q.Episode] = failed[q.Episode] || q.AnimeID == f.AnimeID && q.State == "failed" && q.InfoHash == ""
		}
	}
	for ep := max(f.Progress+1, latest-3); ep <= latest; ep++ {
		if held[ep] || !w.lookDue(f.AnimeID, ep) || w.store.StartsLater(ctx, f.AnimeID, ep) {
			continue
		}
		at, ok := w.store.TakenAt(ctx, f.AnimeID, ep)
		if !ok || time.Since(at) > lookAgainFor {
			continue
		}
		if failed[ep] {
			w.looked(f.AnimeID, ep)
			if w.download(ctx, f.AnimeID, ep, nil) {
				rep.Downloaded++
			}
			continue
		}
		taken, ok, err := w.store.TorrentForEpisode(ctx, f.AnimeID, epKey(ep))
		if err != nil || !ok || taken.Manual {
			continue
		}
		if at, _ := w.store.ResumeAt(ctx, f.AnimeID, epKey(ep)); at > 0 {
			continue
		}
		ranked, err := w.find(ctx, f.AnimeID, ep, prefs, rep)
		if err != nil {
			continue
		}
		w.looked(f.AnimeID, ep)
		takenRel := parse.Parse(taken.Name)
		fix := newestFix(ranked, takenRel)
		best := cmp.Or(fix, firstConfirmed(ranked))
		if best == nil || strings.EqualFold(best.Torrent.InfoHash, taken.InfoHash) {
			continue
		}
		if fix == nil && (wait == 0 || !score.Better(*best, taken.InfoHash, takenRel, ranked, prefs)) {
			continue
		}
		w.log.Info("a better release replaces the one taken", "anime", f.AnimeID, "episode", ep,
			"was", taken.Name, "now", best.Torrent.Title)
		if w.download(ctx, f.AnimeID, ep, best) {
			rep.Downloaded++
		} else if w.queue != nil {
			continue
		}
		if err := w.store.RecordFetched(ctx, best.Torrent.InfoHash, f.AnimeID, ep); err != nil {
			w.log.Warn("record release", "err", err)
		}
	}
}

func (w *Watcher) find(ctx context.Context, animeID, episode int, prefs scorePrefs, rep *WatchReport) ([]score.Result, error) {
	found, err := w.search(ctx, animeID, episode, prefs, rep)
	if err != nil {
		w.log.Warn("watch poll", "anime", animeID, "episode", episode, "err", err)
		return nil, err
	}
	airs := w.store.AirsAt(ctx, animeID, episode)
	found.Results = slices.DeleteFunc(found.Results, func(r score.Result) bool { return packedBefore(r, airs) })
	if rep != nil && (found.Problem == "" || firstConfirmed(found.Results) != nil) {
		w.searched(animeID, episode)
	}
	return found.Results, nil
}

func packedBefore(r score.Result, airs int64) bool {
	return airs > 0 && r.Release.Batch && r.Release.Episode == 0 && r.Release.EpisodeEnd == 0 && r.TotalEpisodes != 1 &&
		!r.Torrent.Published.IsZero() && r.Torrent.Published.Unix() < airs
}

func (w *Watcher) onDisk(ctx context.Context, animeID, episode int) bool {
	if f, err := w.store.LocalEpisode(ctx, animeID, episode); err == nil && f.ID != 0 {
		return true
	}
	_, done, err := w.store.FinishedForEpisode(ctx, animeID, epKey(episode))
	return err == nil && done
}

func firstConfirmed(ranked []score.Result) *score.Result {
	for i := range ranked {
		if ranked[i].AutoPick && ranked[i].Confirmed {
			return &ranked[i]
		}
	}
	return nil
}

func newestFix(ranked []score.Result, taken parse.Release) *score.Result {
	var fix *score.Result
	for i := range ranked {
		r := &ranked[i]
		if r.AutoPick && r.Confirmed && score.Fixes(*r, taken) && (fix == nil || r.Release.Version > fix.Release.Version) {
			fix = r
		}
	}
	return fix
}

func (w *Watcher) lookDue(animeID, episode int) bool {
	w.waitMu.Lock()
	defer w.waitMu.Unlock()
	return time.Since(w.lookedAt[[2]int{animeID, episode}]) >= lookAgainEvery
}

func (w *Watcher) looked(animeID, episode int) {
	w.waitMu.Lock()
	defer w.waitMu.Unlock()
	if w.lookedAt == nil {
		w.lookedAt = map[[2]int]time.Time{}
	}
	w.lookedAt[[2]int{animeID, episode}] = time.Now()
}

type PreviewRow struct {
	AnimeID int    `json:"animeId"`
	Title   string `json:"title"`
	Episode int    `json:"episode,omitempty"`
	State   string `json:"state"`
	Release string `json:"release,omitempty"`
	Size    int64  `json:"size,omitempty"`
	Reason  string `json:"reason,omitempty"`
}

func (w *Watcher) Preview(ctx context.Context) ([]PreviewRow, error) {
	follows, err := w.store.Follows(ctx)
	if err != nil {
		return nil, err
	}
	queued, holds := map[[2]int]bool{}, map[[2]int]bool{}
	if rows, err := w.store.QueuedDownloads(ctx); err == nil {
		for _, q := range rows {
			queued[[2]int{q.AnimeID, q.Episode}] = q.State != "failed"
		}
	}
	if waits, err := w.store.Waits(ctx, 0); err == nil {
		for _, h := range waits {
			holds[[2]int{h.AnimeID, h.Episode}] = true
		}
	}
	out := []PreviewRow{}
	airings := w.airings(ctx)
	var search []int
	for _, f := range follows {
		if !w.autoDownload(ctx, f.AnimeID) {
			continue
		}
		row := PreviewRow{AnimeID: f.AnimeID, Title: w.store.ShownTitle(ctx, f.AnimeID)}
		latest, _ := latestOut(f, w.store.FirstRecorded(ctx, f.AnimeID), airings, time.Now().Unix())
		switch {
		case latest <= f.Progress:
			row.State = "current"
		case w.onDisk(ctx, f.AnimeID, latest):
			row.State, row.Episode = "have", latest
		case queued[[2]int{f.AnimeID, latest}]:
			row.State, row.Episode = "queued", latest
		case !holds[[2]int{f.AnimeID, latest}] && w.store.EpisodeFetched(ctx, f.AnimeID, latest):
			row.State, row.Episode = "taken", latest
		case w.store.SkipsEpisode(ctx, f.AnimeID, latest):
			row.State, row.Episode = "skipped", latest
		default:
			row.Episode = latest
			search = append(search, len(out))
		}
		out = append(out, row)
	}
	var wg sync.WaitGroup
	slots := make(chan struct{}, previewSearches)
	for _, i := range search {
		wg.Go(func() {
			slots <- struct{}{}
			defer func() { <-slots }()
			w.previewEpisode(ctx, &out[i])
		})
	}
	wg.Wait()
	return out, nil
}

const previewSearches = 3

func (w *Watcher) previewEpisode(ctx context.Context, row *PreviewRow) {
	prefs := w.prefsFor(ctx, row.AnimeID)
	ranked, err := w.find(ctx, row.AnimeID, row.Episode, prefs, nil)
	best := firstConfirmed(ranked)
	switch {
	case err != nil:
		row.State, row.Reason = "none", err.Error()
	case best != nil && w.waitFor(ctx, row.AnimeID) > 0 && !score.Ideal(*best, prefs):
		row.State, row.Reason = "wait", fmt.Sprintf("waits up to %s for %s", plainHours(w.waitFor(ctx, row.AnimeID)), score.Wanted(prefs))
		row.Release, row.Size = best.Torrent.Title, best.EpisodeBytes()
	case best != nil:
		row.State, row.Release, row.Size = "download", best.Torrent.Title, best.EpisodeBytes()
	case len(ranked) > 0 && ranked[0].Blocked != "":
		row.State, row.Release, row.Reason = "blocked", ranked[0].Torrent.Title, ranked[0].Blocked
	case len(ranked) > 0:
		row.State, row.Reason = "none", "found only releases that don't name this episode"
	default:
		row.State, row.Reason = "none", "no release found yet"
	}
}

func plainHours(d time.Duration) string {
	if h := int(d.Hours()); h != 1 {
		return fmt.Sprintf("%d hours", h)
	}
	return "1 hour"
}

func (w *Watcher) autoDownload(ctx context.Context, animeID int) bool {
	prefs, err := w.store.Prefs(ctx, animeID)
	return err == nil && prefs.Bool("autodownload.enabled")
}

func (w *Watcher) download(ctx context.Context, animeID, episode int, pick *score.Result) bool {
	if w.queue == nil {
		return false
	}
	if pick == nil && w.store.StartsLater(ctx, animeID, episode) {
		return true
	}
	var err error
	if pick != nil {
		err = w.store.EnqueueRelease(ctx, animeID, 0, episode, pick.Torrent.InfoHash, pick.Torrent.Title)
	} else {
		_, err = w.store.Enqueue(ctx, animeID, 0, []int{episode})
	}
	if err != nil {
		w.log.Warn("auto-download", "anime", animeID, "episode", episode, "err", err)
		return false
	}
	w.queue.Wake()

	w.log.Info("auto-download queued", "anime", animeID, "episode", episode)
	return true
}

func (w *Watcher) notify(ctx context.Context, animeID, episode int, r *score.Result, with map[int]*score.Result, auto bool) error {
	var at int64
	if !r.Torrent.Published.IsZero() {
		at = r.Torrent.Published.Unix()
	}
	releases := map[int]string{episode: r.Torrent.InfoHash}
	payload := map[string]any{}
	heading := fmt.Sprintf("Episode %d is available", episode)
	if cards, err := w.store.ShowCards(ctx, []int{animeID}); err == nil && cards[animeID].Film {
		heading = "The film is available"
	}
	opens := episode - len(with)
	if opens < episode {
		joined := "to"
		if len(with) == 1 {
			joined = "and"
		}
		heading = fmt.Sprintf("Episodes %d %s %d are available", opens, joined, episode)
		payload["through"], r = episode, with[opens]
	}
	if !auto {
		for ep, earlier := range with {
			releases[ep] = earlier.Torrent.InfoHash
		}
	}
	payload["infoHash"] = r.Torrent.InfoHash
	_, err := w.store.AddNotification(ctx, store.Notification{
		Kind:      store.NotifyRelease,
		AnimeID:   &animeID,
		Episode:   &opens,
		Title:     heading,
		Body:      r.Torrent.Title,
		Payload:   payload,
		CreatedAt: at,
		Releases:  releases,
	})
	return err
}

func (w *Watcher) prefsFor(ctx context.Context, animeID int) scorePrefs {
	p, err := w.store.Prefs(ctx, animeID)
	if err != nil {
		return defaultScorePrefs()
	}
	return prefsFromSettings(p)
}

func audioFilter(pref string) func(parse.Release) bool {
	switch strings.ToLower(pref) {
	case "dub":
		return func(r parse.Release) bool {
			return r.DualAudio || mentionsDub(r)
		}
	case "either", "both":
		return func(parse.Release) bool { return true }
	default:
		return func(r parse.Release) bool {
			return r.DualAudio || !mentionsDub(r)
		}
	}
}

func mentionsDub(r parse.Release) bool {
	lower := strings.ToLower(r.Raw)
	return strings.Contains(lower, "dub") || strings.Contains(lower, "english audio")
}
