package library

import (
	"cmp"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"log/slog"
	"math"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"yoru/internal/indexer"
	"yoru/internal/parse"
	"yoru/internal/player"
	"yoru/internal/score"
	"yoru/internal/sound"
	"yoru/internal/store"
	"yoru/internal/torrent"
	"yoru/internal/transcode"
)

type Player interface {
	Play(ctx context.Context, opts player.Options) error
	Events() <-chan player.Event
	Stop()
}

type Playback struct {
	store   *store.Store
	finder  *Finder
	torrent *torrent.Client
	player  Player

	players  map[string]Player
	sync     *Sync
	enricher *Enricher
	prefetch *Prefetcher
	cache    *Cache
	prober   Prober

	presence *Presence
	cacheDir string
	log      *slog.Logger

	trackGen   atomic.Uint64
	trackEp    atomic.Uint64
	advanceErr atomic.Pointer[string]
	turn       desktopTurn
	findSkips  func(animeID, episode int, parts []string) bool
	streamed   func(animeID, episode int) bool

	yieldMu    sync.Mutex
	yielded    []string
	leftBehind map[int][]string
	starting   int

	queue     *Downloader
	outsideMu sync.Mutex
	outside   map[string]store.TorrentRecord

	stageMu sync.Mutex
	stages  map[string]Stage

	stageHeld map[string]int
}

type Prober interface {
	Probe(ctx context.Context, source string) (*transcode.MediaInfo, error)
}

const probeDeadline = 12 * time.Second

const relationsDeadline = 10 * time.Second

func NewPlayback(s *store.Store, f *Finder, tc *torrent.Client, p Player, cacheDir string, log *slog.Logger) *Playback {
	return &Playback{store: s, finder: f, torrent: tc, player: p, cacheDir: cacheDir, log: log}
}

func (p *Playback) WithSync(s *Sync) *Playback             { p.sync = s; return p }
func (p *Playback) WithEnricher(e *Enricher) *Playback     { p.enricher = e; return p }
func (p *Playback) WithPrefetcher(f *Prefetcher) *Playback { p.prefetch = f; return p }
func (p *Playback) WithCache(c *Cache) *Playback           { p.cache = c; return p }
func (p *Playback) WithProber(pr Prober) *Playback         { p.prober = pr; return p }
func (p *Playback) WithPresence(pr *Presence) *Playback    { p.presence = pr; return p }
func (p *Playback) WithQueue(d *Downloader) *Playback      { p.queue = d; return p }
func (p *Playback) WithPlayer(name string, pl Player) *Playback {
	if p.players == nil {
		p.players = map[string]Player{}
	}
	p.players[name] = pl
	return p
}

func (p *Playback) external(ctx context.Context) (string, Player) {
	prefs, err := p.store.Prefs(ctx, 0)
	if err == nil {
		if name := prefs.String("playback.player"); name != "" {
			if pl, ok := p.players[name]; ok {
				return name, pl
			}
		}
	}
	return "mpv", p.player
}

func (p *Playback) browserChosen(ctx context.Context) bool {
	prefs, err := p.store.Prefs(ctx, 0)
	return err == nil && prefs.String("playback.player") == "browser"
}

func (p *Playback) StopPlayers() {
	p.turn.stop()
	if p.player != nil {
		p.player.Stop()
	}
	for _, pl := range p.players {
		pl.Stop()
	}
}

func (p *Playback) PlayerOpen() bool {
	open := func(pl Player) bool {
		r, ok := pl.(interface{ Running() bool })
		return ok && r.Running()
	}
	if open(p.player) {
		return true
	}
	for _, pl := range p.players {
		if open(pl) {
			return true
		}
	}
	return false
}

type PlayRequest struct {
	AnimeID  int
	Episode  int
	Season   int
	InfoHash string
	External bool
	AllowRaw bool
	Keep     bool
	Arrival  string

	AudioChosen bool
	Prefs       score.Preferences

	auto    bool
	after   uint64
	patient bool
	readied bool
}

const (
	ArrivalBack  = "back"
	ArrivalMoved = "moved"
)

func (req PlayRequest) otherAudio(name string) bool {
	prefs := req.Prefs
	prefs.AllowRaw = true
	return req.AudioChosen && score.Unwanted(score.Candidate{Release: parse.Parse(name)}, prefs)
}

func (p *Playback) SavedAudio(ctx context.Context, animeID, episode int) bool {
	own, err := p.store.AnimePrefs(ctx, animeID)
	if err != nil || own["audio.prefer"] != "sub" && own["audio.prefer"] != "dub" {
		return false
	}
	rec, held, err := p.store.PlayableForEpisode(ctx, animeID, epKey(episode))
	return err == nil && !(held && !rec.LetGo && (rec.Manual || rec.Picked))
}

func (p *Playback) Automatic(ctx context.Context, animeID, episode int) error {
	return p.store.LetGoOfPick(ctx, animeID, epKey(episode))
}

func (p *Playback) lacksAudio(ctx context.Context, req PlayRequest, path string) bool {
	if !req.otherAudio(filepath.Base(path)) {
		return false
	}
	if p.prober == nil {
		return true
	}
	ctx, cancel := context.WithTimeout(ctx, probeDeadline)
	defer cancel()
	info, err := p.prober.Probe(ctx, path)
	if err != nil || info == nil {
		return true
	}
	wanted := "ja"
	if req.Prefs.Audio == "dub" {
		wanted = "en"
	}
	return !slices.ContainsFunc(info.Audio, func(a transcode.Stream) bool {
		lang := strings.ToLower(a.Language)
		return lang == "" || lang == "und" || strings.HasPrefix(lang, wanted) || wanted == "ja" && lang == "jp"
	})
}

func (req PlayRequest) ruledOut(name, file string) bool {
	rel := parse.Parse(name)
	if strings.EqualFold(filepath.Ext(file), ".ts") {
		rel.Extension = "ts"
	}
	prefs := req.Prefs
	prefs.AllowRaw = req.AllowRaw
	if !req.AudioChosen {
		prefs.Audio = ""
	}
	return score.Unwanted(score.Candidate{Release: rel}, prefs)
}

func (req PlayRequest) rulesOut(rec store.TorrentRecord) bool {
	req.AllowRaw = req.AllowRaw || rec.Picked
	return req.InfoHash == "" && req.ruledOut(rec.Name, rec.FilePath) &&
		(rec.Title == "" || req.ruledOut(rec.Title, rec.FilePath))
}

type Session struct {
	AnimeID   int     `json:"animeId"`
	Episode   int     `json:"episode"`
	Title     string  `json:"title"`
	Source    string  `json:"source"`
	InfoHash  string  `json:"infoHash,omitempty"`
	FileIndex int     `json:"fileIndex"`
	StreamURL string  `json:"streamUrl"`
	LocalPath string  `json:"-"`
	StartAt   float64 `json:"startAt"`
	Player    string  `json:"player"`
	Picked    bool    `json:"picked,omitempty"`

	Size int64 `json:"size,omitempty"`
}

func (p *Playback) Start(ctx context.Context, req PlayRequest) (*Session, error) {
	if req.External && !req.auto {
		if session := p.alreadyOpen(ctx, req); session != nil {
			return session, nil
		}
		defer p.turn.takeOver()()
	}
	if req.InfoHash == "" {
		if session, ok, err := p.startSharper(ctx, req); ok || err != nil {
			return session, err
		}
		if session, ok, err := p.startLocal(ctx, req); err != nil {
			return nil, err
		} else if ok {
			return session, nil
		}
	}

	defer p.pauseLeftBehind(context.WithoutCancel(ctx), req.AnimeID, req.Episode)
	p.EnterStage(req.AnimeID, req.Episode, Stage{Step: "search"})
	defer p.ClearStage(req.AnimeID, req.Episode)

	p.yieldMu.Lock()
	p.starting++
	p.yieldMu.Unlock()
	started := false
	defer func() {
		p.yieldMu.Lock()
		p.starting--
		p.yieldMu.Unlock()
		if !started {
			p.resumeYielded(context.WithoutCancel(ctx))
			return
		}
		time.AfterFunc(unopenedResume, func() {
			ctx, cancel := context.WithTimeout(context.Background(), time.Minute)
			defer cancel()
			p.resumeYielded(ctx)
		})
	}()
	p.yield(ctx, req.AnimeID, req.Episode)

	if req.InfoHash == "" && !p.holdsFinished(ctx, req) {
		p.prefetch.AwaitPrepare(ctx, req.AnimeID, req.Episode)
	}

	if req.InfoHash == "" || p.recordedRelease(ctx, req) {
		if session, ok, err := p.reattach(ctx, req); err != nil {
			return nil, err
		} else if ok {
			started = true
			p.unpauseInLine(ctx, req, session.InfoHash)
			return session, nil
		}
	}

	release, added, live, file, fileIndex, err := p.attach(ctx, req)
	if err != nil {
		if session, ok := p.finishedPick(ctx, req); ok {
			started = true
			return session, nil
		}
		if session, ok := p.readiedAnyway(ctx, req, err); ok {
			started = true
			return session, nil
		}
		return nil, p.mentionOwnFile(ctx, req, err)
	}

	rec := store.TorrentRecord{
		InfoHash:  release.Torrent.InfoHash,
		EngineID:  live.ID,
		Name:      added.Details.Name,
		Title:     release.Torrent.Title,
		TotalSize: file.Length,
		AnimeID:   req.AnimeID,
		EpKey:     epKey(req.Episode),
		FileIndex: fileIndex,
		FilePath:  file.Name,
		Manual:    req.InfoHash != "",
		Picked:    req.InfoHash != "",
	}
	if err := p.store.RecordTorrent(context.WithoutCancel(ctx), rec); err != nil {
		p.log.Warn("record torrent", "err", err)
	}
	if p.prefetch != nil {
		p.prefetch.Unpause(context.WithoutCancel(ctx), rec)
	}
	p.unpauseInLine(ctx, req, rec.InfoHash)
	dropSuperseded(ctx, p.store, p.torrent, p.log, req.AnimeID, epKey(req.Episode), nil)

	resume, _ := p.store.ResumeAt(ctx, req.AnimeID, epKey(req.Episode))
	session := &Session{
		AnimeID:   req.AnimeID,
		Episode:   req.Episode,
		Title:     release.Torrent.Title,
		InfoHash:  release.Torrent.InfoHash,
		FileIndex: fileIndex,
		StreamURL: p.torrent.StreamURL(live.ID, fileIndex),
		Source:    "torrent",
		StartAt:   resume,
		Player:    "browser",
		Picked:    rec.Picked,
		Size:      file.Length,
	}

	if req.External {
		if err := p.launch(ctx, req, session); err != nil {
			return nil, err
		}
	}

	started = true
	p.prefetchAfter(req)
	return session, nil
}

var unopenedResume = 2 * time.Minute

func (p *Playback) unpauseInLine(ctx context.Context, req PlayRequest, playing string) {
	if waiting := p.store.QueuedRelease(ctx, req.AnimeID, epKey(req.Episode)); waiting != "" && !strings.EqualFold(waiting, playing) {
		return
	}
	changed, err := p.store.SetQueuedPaused(context.WithoutCancel(ctx), req.AnimeID, epKey(req.Episode), false)
	if err != nil {
		p.log.Warn("resume the paused episode in line", "anime", req.AnimeID, "episode", req.Episode, "err", err)
	}
	if changed {
		p.queue.Wake()
	}
}

func outsideID(animeID, episode int, gen uint64) string {
	return fmt.Sprintf("%s-mpv%d", lineKey(animeID, epKey(episode)), gen)
}

func (p *Playback) whole(ctx context.Context, hash string, index int) bool {
	if p.cache == nil {
		return p.store.FileComplete(ctx, hash, index)
	}
	return p.cache.WholeFile(ctx, hash, index)
}

func (p *Playback) holdQueue(ctx context.Context, id string, s *Session) {
	if p.queue == nil || s.InfoHash == "" {
		return
	}
	if prefs, err := p.store.Prefs(ctx, 0); err == nil && prefs.String("downloads.while_watching") == "continue" {
		return
	}
	if p.whole(ctx, s.InfoHash, s.FileIndex) {
		return
	}
	p.outsideMu.Lock()
	if p.outside == nil {
		p.outside = map[string]store.TorrentRecord{}
	}
	p.outside[id] = store.TorrentRecord{InfoHash: s.InfoHash, FileIndex: s.FileIndex}
	p.outsideMu.Unlock()
	p.queue.Hold(id)
}

func (p *Playback) freeQueue(id string) {
	p.outsideMu.Lock()
	_, held := p.outside[id]
	delete(p.outside, id)
	p.outsideMu.Unlock()
	if held {
		p.queue.Release(id)
	}
}

func (p *Playback) OutsideArriving(ctx context.Context, id string) bool {
	if p == nil {
		return false
	}
	p.outsideMu.Lock()
	f, held := p.outside[id]
	p.outsideMu.Unlock()
	return held && !p.whole(ctx, f.InfoHash, f.FileIndex)
}

func (p *Playback) recordedRelease(ctx context.Context, req PlayRequest) bool {
	rec, ok, err := p.store.TorrentForEpisode(ctx, req.AnimeID, epKey(req.Episode))
	return err == nil && ok && strings.EqualFold(rec.InfoHash, req.InfoHash)
}

func (p *Playback) holdsFinished(ctx context.Context, req PlayRequest) bool {
	rec, ok, err := p.store.PlayableForEpisode(ctx, req.AnimeID, epKey(req.Episode))
	return err == nil && ok && p.store.FileComplete(ctx, rec.InfoHash, rec.FileIndex) &&
		!req.rulesOut(rec) && heldStands(ctx, p.store, p.finder, req.AnimeID, req.Episode, rec)
}

func (p *Playback) EngineAddr() string {
	if p == nil || p.torrent == nil {
		return ""
	}
	return p.torrent.Addr()
}

func (p *Playback) prefetchAfter(req PlayRequest) {
	if req.Keep {
		return
	}
	p.prefetch.Prepare(req.AnimeID, req.Episode, req.Season, req.Prefs)
	p.prefetch.Next(req.AnimeID, req.Episode, req.Season, req.Prefs)
}

func (p *Playback) startSharper(ctx context.Context, req PlayRequest) (*Session, bool, error) {
	if p.torrent == nil {
		return nil, false, nil
	}
	rec, ok, err := p.store.FinishedForEpisode(ctx, req.AnimeID, epKey(req.Episode))
	if err != nil || !ok {
		return nil, false, nil
	}
	own, ok := localCopy(ctx, p.store, p.log, req.AnimeID, req.Episode)
	if !ok {
		return nil, false, nil
	}
	res := keptRelease(store.KeptCopy{Name: cmp.Or(rec.Title, rec.Name), Path: rec.FilePath}).Resolution
	if !sharper(res, own.Resolution) || score.ResolutionRank(res, req.Prefs) < score.ResolutionRank(own.Resolution, req.Prefs) {
		return nil, false, nil
	}
	wanted := req
	wanted.AudioChosen = true
	if wanted.rulesOut(rec) {
		return nil, false, nil
	}

	if other, ok, err := p.store.TorrentForEpisode(ctx, req.AnimeID, epKey(req.Episode)); err != nil {
		return nil, false, nil
	} else if ok && !strings.EqualFold(other.InfoHash, rec.InfoHash) {
		rec.Aside = true
	}

	p.EnterStage(req.AnimeID, req.Episode, Stage{Step: "search"})
	defer p.ClearStage(req.AnimeID, req.Episode)
	session, ok, err := p.resumeHeld(ctx, req, rec, true)
	if ok {
		p.log.Info("the download is sharper than the file in the library, playing the download",
			"anime", req.AnimeID, "episode", req.Episode, "download", res, "file", own.Resolution)
		return session, true, err
	}
	if err != nil {
		p.log.Info("the sharper download can't play now, playing the file in the library", "anime", req.AnimeID, "episode", req.Episode, "err", err)
	}
	return nil, false, ctx.Err()
}

func (p *Playback) startLocal(ctx context.Context, req PlayRequest) (*Session, bool, error) {
	f, ok := localCopy(ctx, p.store, p.log, req.AnimeID, req.Episode)
	if !ok {
		return nil, false, nil
	}
	wanted := req
	wanted.AudioChosen = true
	if p.lacksAudio(ctx, wanted, f.Path) {
		if other, ok := p.localWithAudio(ctx, wanted); ok {
			f = other
		} else if req.AudioChosen && p.torrent != nil {
			p.log.Info("local file has the other audio, looking for a release", "anime", req.AnimeID, "episode", req.Episode, "path", f.Path)
			return nil, false, nil
		}
	}

	resume, _ := p.store.ResumeAt(ctx, req.AnimeID, epKey(req.Episode))
	session := &Session{
		AnimeID:   req.AnimeID,
		Episode:   req.Episode,
		Title:     filepath.Base(f.Path),
		Source:    "local",
		StreamURL: fmt.Sprintf("/api/local/%d/stream", f.ID),
		LocalPath: f.Path,
		StartAt:   resume,
		Player:    "browser",
		Size:      f.Size,
	}

	if req.External {
		if err := p.launch(ctx, req, session); err != nil {
			return nil, false, err
		}
	}

	p.log.Info("playing local file", "anime", req.AnimeID, "episode", req.Episode, "path", f.Path)
	p.prefetchAfter(req)
	return session, true, nil
}

func (p *Playback) mentionOwnFile(ctx context.Context, req PlayRequest, err error) error {
	if !req.AudioChosen || req.InfoHash != "" {
		return err
	}
	if _, ok := localCopy(ctx, p.store, p.log, req.AnimeID, req.Episode); !ok {
		return err
	}
	const own = ". Your own file has the other audio; switch the show back to play it"
	var none *NoRelease
	if errors.As(err, &none) {
		none.message += own
		return err
	}
	return fmt.Errorf("%w%s", err, own)
}

func (p *Playback) localWithAudio(ctx context.Context, req PlayRequest) (store.LocalFile, bool) {
	files, err := p.store.LocalCopies(ctx, req.AnimeID, req.Episode)
	if err != nil {
		return store.LocalFile{}, false
	}
	for _, f := range files {
		if p.lacksAudio(ctx, req, f.Path) {
			continue
		}
		if _, err := os.Stat(f.Path); err == nil {
			return f, true
		}
	}
	return store.LocalFile{}, false
}

func (p *Playback) reattach(ctx context.Context, req PlayRequest) (*Session, bool, error) {
	if req.InfoHash != "" {
		rec, found, err := p.store.TorrentForEpisode(ctx, req.AnimeID, epKey(req.Episode))
		if err != nil || !found || !strings.EqualFold(rec.InfoHash, req.InfoHash) {
			return nil, false, nil
		}
		return p.resumeHeld(ctx, req, rec, true)
	}
	rec, found, err := p.store.PlayableForEpisode(ctx, req.AnimeID, epKey(req.Episode))
	if err != nil || found && rec.LetGo {
		return nil, false, nil
	}
	session, ok, err := p.resumeHeld(ctx, req, rec, found)
	if ok || err != nil || !found || !rec.Picked || ctx.Err() != nil {
		return session, ok, err
	}
	finished, ok, err := p.store.FinishedForEpisode(ctx, req.AnimeID, epKey(req.Episode))
	if err != nil || !ok || strings.EqualFold(finished.InfoHash, rec.InfoHash) && finished.FileIndex == rec.FileIndex {
		return nil, false, nil
	}
	p.log.Info("the release picked by hand can't play now; playing the finished copy",
		"anime", req.AnimeID, "episode", req.Episode, "picked", rec.Name, "finished", finished.Name)
	return p.resumeHeld(ctx, req, finished, true)
}

func (p *Playback) finishedPick(ctx context.Context, req PlayRequest) (*Session, bool) {
	if req.InfoHash != "" || ctx.Err() != nil {
		return nil, false
	}
	rec, found, err := p.store.FinishedForEpisode(ctx, req.AnimeID, epKey(req.Episode))
	if err != nil || !found || !rec.LetGo {
		return nil, false
	}
	session, ok, err := p.resumeHeld(ctx, req, rec, true)
	return session, ok && err == nil
}

func (p *Playback) readiedAnyway(ctx context.Context, req PlayRequest, why error) (*Session, bool) {
	var none *NoRelease
	if req.InfoHash != "" || ctx.Err() != nil || errors.As(why, &none) && (!none.unanswered || none.Found > 0) {
		return nil, false
	}
	rec, found, err := p.store.PlayableForEpisode(ctx, req.AnimeID, epKey(req.Episode))
	if err != nil || !found || rec.LetGo || !p.prefetch.chosenBeforeRules(ctx, rec) {
		return nil, false
	}
	name, prefs := cmp.Or(rec.Title, rec.Name), req.Prefs
	prefs.AllowRaw = req.AllowRaw
	if score.Refused(score.Candidate{
		Release: parse.Parse(name),
		Torrent: indexer.Torrent{Title: name, InfoHash: rec.InfoHash, Size: rec.TotalSize},
	}, prefs) {
		return nil, false
	}
	p.log.Info("the release sites don't answer; playing the release made ready before the rules changed",
		"anime", req.AnimeID, "episode", req.Episode, "release", rec.Name, "err", why)
	req.readied = true
	session, ok, err := p.resumeHeld(ctx, req, rec, true)
	return session, ok && err == nil
}

func (p *Playback) resumeHeld(ctx context.Context, req PlayRequest, rec store.TorrentRecord, found bool) (*Session, bool, error) {
	playing := false
	if !found {
		var ok bool
		if rec, ok = p.prefetch.Fetching(req.AnimeID, req.Episode); !ok {
			return nil, false, nil
		}
		recorded := false
		defer func() {
			if !recorded && !playing {
				p.handBack(context.WithoutCancel(ctx), req, rec.InfoHash)
			}
		}()
		defer func() {
			got, ok, err := p.store.TorrentForEpisode(context.WithoutCancel(ctx), req.AnimeID, epKey(req.Episode))
			recorded = err == nil && ok && strings.EqualFold(got.InfoHash, rec.InfoHash)
		}()
	}

	if !heldStands(ctx, p.store, p.finder, req.AnimeID, req.Episode, rec) {
		p.log.Warn("held release names another show, searching again",
			"anime", req.AnimeID, "episode", req.Episode, "release", rec.Name)
		return nil, false, nil
	}
	if req.rulesOut(rec) {
		return nil, false, nil
	}
	if req.InfoHash == "" && !req.readied && p.prefetch.chosenBeforeRules(ctx, rec) {
		p.log.Info("held release was only made ready, before the rules changed; searching again", "anime", req.AnimeID, "episode", req.Episode, "release", rec.Name)
		return nil, false, nil
	}
	if !rec.Manual && p.prefetch != nil && p.prefetch.ruledOut(rec.InfoHash) && !p.store.FileComplete(ctx, rec.InfoHash, rec.FileIndex) {
		p.log.Info("held release was found too slow, racing the others", "anime", req.AnimeID, "episode", req.Episode, "release", rec.Name)
		return nil, false, nil
	}

	live, err := p.torrent.Live(ctx)
	if err != nil {
		return nil, false, fmt.Errorf("list downloads: %w", err)
	}
	id, held := live[strings.ToLower(rec.InfoHash)]
	if !held && p.store.TorrentFinishedOrKept(ctx, rec.InfoHash) {
		magnet := "magnet:?xt=urn:btih:" + strings.ToLower(rec.InfoHash)
		readd, cancel := context.WithTimeout(ctx, 20*time.Second)
		added, err := p.torrent.Add(readd, magnet, torrent.File{Name: rec.FilePath})
		cancel()
		if err == nil {
			p.log.Info("re-added a kept download the engine had lost", "anime", req.AnimeID, "episode", req.Episode)
			id, held = added.ID, true
		} else if now, lerr := p.torrent.Live(context.WithoutCancel(ctx)); lerr == nil {
			if stuck, ok := now[strings.ToLower(rec.InfoHash)]; ok {
				if ferr := p.torrent.Forget(context.WithoutCancel(ctx), stuck); ferr != nil {
					p.log.Warn("let go of a re-add that got no metadata", "torrent", stuck, "err", ferr)
				}
			}
		}
	}
	if !held {
		return nil, false, nil
	}
	if p.finder != nil && rec.FileIndex >= 0 && !rec.Manual {
		if detail, derr := p.torrent.Details(ctx, id); derr == nil && len(detail.Files) > 1 {
			scope := p.finder.PackScope(ctx, req.AnimeID, req.Episode, req.Season)
			numbers := fileNumbers(ctx, p.store, req.AnimeID, req.Episode)
			if f, i, ok := torrent.PickByTitle(detail.Files, req.Episode, numbers, scope); ok && i != rec.FileIndex {
				p.log.Info("held pack is numbered in another order; playing the file titled for this episode",
					"anime", req.AnimeID, "episode", req.Episode, "was", rec.FilePath, "now", f.Name)
				rec.FileIndex, rec.FilePath, rec.TotalSize = i, f.Name, f.Length
			}
		}
	}

	if p.prefetch != nil {
		p.prefetch.Unpause(ctx, rec)
	}
	if rec.FileIndex >= 0 {
		if err := p.torrent.IncludeFile(ctx, id, rec.FileIndex, true); err != nil {
			p.log.Debug("include the episode playing", "torrent", id, "err", err)
		}
	}
	if p.prefetch != nil {
		defer p.prefetch.claimWhile(rec.InfoHash)()
	}
	if err := p.torrent.Start(ctx, id); err != nil {
		p.log.Debug("resume download", "torrent", id, "err", err)
	}
	p.SetStage(req.AnimeID, req.Episode, Stage{Step: "data", Release: rec.Name})
	quiet := p.report(ctx, id, func(s torrent.Stats) { p.SetStage(req.AnimeID, req.Episode, arriving(rec.Name, s)) })
	picked := rec.Picked || req.InfoHash != ""
	stopLooking := p.lookAhead(ctx, req, id, picked)
	err = p.warmed(ctx, id, rec.FileIndex, rec.Picked)
	quiet()
	stopLooking()
	if err != nil {
		if stats, serr := p.torrent.Stats(ctx, id); serr == nil && stats.Checking() {
			return nil, false, fmt.Errorf("episode %d is still being verified after a restart; try again in a minute", req.Episode)
		}
		p.log.Warn("held release is not delivering, searching again",
			"anime", req.AnimeID, "episode", req.Episode, "err", err)
		p.SetStage(req.AnimeID, req.Episode, Stage{Step: "search"})
		return nil, false, nil
	}

	if err := p.store.RecordTorrent(ctx, store.TorrentRecord{
		InfoHash: rec.InfoHash, EngineID: id, Name: rec.Name, Title: rec.Title, TotalSize: rec.TotalSize,
		AnimeID: req.AnimeID, EpKey: epKey(req.Episode),
		FileIndex: rec.FileIndex, FilePath: rec.FilePath, Manual: rec.Manual || req.InfoHash != "", Picked: picked,
		Aside: rec.Aside,
	}); err != nil {
		p.log.Warn("record torrent", "err", err)
	}
	playing = true

	resume, _ := p.store.ResumeAt(ctx, req.AnimeID, epKey(req.Episode))
	session := &Session{
		AnimeID:   req.AnimeID,
		Episode:   req.Episode,
		Title:     rec.Name,
		InfoHash:  rec.InfoHash,
		FileIndex: rec.FileIndex,
		StreamURL: p.torrent.StreamURL(id, rec.FileIndex),
		Source:    "torrent",
		StartAt:   resume,
		Player:    "browser",
		Picked:    picked,
		Size:      rec.TotalSize,
	}

	if req.External {
		if err := p.launch(ctx, req, session); err != nil {
			return nil, true, err
		}
	}

	p.log.Info("resumed the release already held", "anime", req.AnimeID, "episode", req.Episode)
	p.prefetchAfter(req)
	return session, true, nil
}

func (p *Playback) lookAhead(ctx context.Context, req PlayRequest, id int, picked bool) (stop func() bool) {
	before, err := p.torrent.Stats(ctx, id)
	if picked || p.finder == nil || err != nil || before.Checking() {
		return func() bool { return false }
	}
	return time.AfterFunc(peerProbeDeadline, func() {
		if stats, err := p.torrent.Stats(ctx, id); err != nil || stats.Received() > before.Received() {
			return
		}
		p.log.Info("the release already held is silent, looking for others meanwhile", "anime", req.AnimeID, "episode", req.Episode)
		req.Prefs.AllowRaw = req.AllowRaw
		if _, err := p.finder.Find(ctx, Request{AnimeID: req.AnimeID, Episode: req.Episode, Season: req.Season, Prefs: req.Prefs}); err != nil {
			p.log.Debug("look for others meanwhile", "anime", req.AnimeID, "episode", req.Episode, "err", err)
		}
	}).Stop
}

var peerProbeDeadline = 8 * time.Second

const engineReadyDeadline = 4 * time.Minute

var (
	raceStagger  = 6 * time.Second
	raceWidth    = 3
	racePatience = 30 * time.Second
	raceQuiet    = 10 * time.Second
)

func (p *Playback) warmed(ctx context.Context, id, fileIndex int, picked bool) error {
	if err := p.torrent.WaitLive(ctx, id, engineReadyDeadline); err != nil {
		return err
	}

	warm, cancel := context.WithTimeout(ctx, peerProbeDeadline)
	err := p.torrent.PrewarmHead(warm, id, fileIndex, 2<<20)
	cancel()
	if err == nil || ctx.Err() != nil {
		return err
	}

	stats, statErr := p.torrent.Stats(ctx, id)
	if statErr != nil {
		return err
	}

	if err := writeProblem(stats); err != nil {
		return err
	}
	if !picked && stats.Received() == 0 && stats.Peers() == 0 {
		return fmt.Errorf("%w after %s", errNoPeers, peerProbeDeadline)
	}

	p.log.Info("release is slow, waiting",
		"torrent", id, "bytes", stats.Received(), "peers", stats.Peers())
	stall := headStall
	if picked {
		stall = pickedStall
	}
	return p.awaitHead(ctx, id, fileIndex, stats.Received(), stall)
}

var stagePoll = time.Second

func (p *Playback) report(ctx context.Context, id int, tell func(torrent.Stats)) (stop func()) {
	ctx, cancel := context.WithCancel(ctx)
	done := make(chan struct{})
	go func() {
		defer close(done)
		tick := time.NewTicker(stagePoll)
		defer tick.Stop()
		for {
			select {
			case <-ctx.Done():
				return
			case <-tick.C:
			}
			if stats, err := p.torrent.Stats(ctx, id); err == nil {
				tell(stats)
			}
		}
	}()
	return func() {
		cancel()
		<-done
	}
}

func arriving(release string, s torrent.Stats) Stage {
	if s.Checking() {
		return Stage{Step: "checking", Release: release}
	}
	return Stage{Step: "data", Release: release, Peers: s.Peers(), Bytes: s.Received(), Asked: true}
}

var (
	headPoll    = 3 * time.Second
	headStall   = 45 * time.Second
	headCap     = 6 * time.Minute
	pickedStall = 3 * time.Minute
)

func (p *Playback) awaitHead(
	ctx context.Context, id, fileIndex int, seen int64, stall time.Duration,
) error {
	read, stop := context.WithTimeout(ctx, headCap)
	defer stop()
	done := make(chan error, 1)
	go func() { done <- p.torrent.PrewarmHead(read, id, fileIndex, 2<<20) }()

	tick := time.NewTicker(headPoll)
	defer tick.Stop()
	moved := time.Now()
	for {
		select {
		case err := <-done:
			return err
		case <-tick.C:
		}
		stats, err := p.torrent.Stats(ctx, id)
		if err != nil {
			continue
		}
		if err := writeProblem(stats); err != nil {
			stop()
			<-done
			return err
		}
		if got := stats.Received(); got > seen {
			seen, moved = got, time.Now()
		}
		if time.Since(moved) > stall {
			stop()
			<-done
			return fmt.Errorf("%w: nothing arrived for %s", errStalled, stall)
		}
	}
}

const inspectAhead = 3

type inspection struct {
	torrent *torrent.Torrent
	err     error
}

func (p *Playback) inspect(ctx context.Context, picked bool, magnet string) (*torrent.Torrent, error) {
	if picked {
		return p.torrent.InspectPicked(ctx, magnet)
	}
	return p.torrent.Inspect(ctx, magnet)
}

func (p *Playback) inspectAhead(ctx context.Context, picked bool, candidates []score.Result) []chan inspection {
	pending := make([]chan inspection, len(candidates))
	for i := 0; i < len(candidates) && i < inspectAhead; i++ {
		pending[i] = make(chan inspection, 1)
		go func(i int, magnet string) {
			got, err := p.inspect(ctx, picked, magnet)
			pending[i] <- inspection{torrent: got, err: err}
		}(i, candidates[i].Torrent.Magnet())
	}
	return pending
}

func (p *Playback) awaitInspect(
	ctx context.Context, pending []chan inspection, i int, picked bool, magnet string,
) (*torrent.Torrent, error) {
	if i >= len(pending) || pending[i] == nil {
		return p.inspect(ctx, picked, magnet)
	}
	select {
	case got := <-pending[i]:
		return got.torrent, got.err
	case <-ctx.Done():
		return nil, ctx.Err()
	}
}

func (p *Playback) attach(ctx context.Context, req PlayRequest) (
	score.Result, *torrent.Torrent, *torrent.Torrent, torrent.File, int, error,
) {
	var failed []string
	silent := fmt.Errorf("the release found for episode %d is not delivering", req.Episode)
	if p.prefetch != nil && req.InfoHash == "" {
		ranked, best := p.prefetch.takeRanked(req.AnimeID, req.Episode), ""
		if len(ranked) > 0 {
			best = ranked[0].Release.Resolution
		}
		ready := slices.DeleteFunc(ranked, func(r score.Result) bool {
			return req.ruledOut(r.Torrent.Title, r.Torrent.Title) || p.prefetch.ruledOut(r.Torrent.InfoHash)
		})
		if len(ready) > 0 && ready[0].Release.Resolution == best {
			r, a, l, f, fi, err := p.attachFrom(ctx, req, ready)
			if err == nil {
				return r, a, l, f, fi, nil
			}
			silent = err
			for _, r := range ready {
				failed = append(failed, strings.ToLower(r.Torrent.InfoHash))
			}
			p.log.Info("resolved releases did not deliver, searching",
				"anime", req.AnimeID, "episode", req.Episode)
		}
	}

	candidates, unheard, err := p.candidates(ctx, req)
	if err != nil {
		return score.Result{}, nil, nil, torrent.File{}, 0, err
	}
	if p.prefetch != nil && req.InfoHash == "" {
		ruled := func(r score.Result) bool { return p.prefetch.ruledOut(r.Torrent.InfoHash) }
		for moved := true; moved; {
			moved = false
			for i := 0; i+1 < len(candidates); i++ {
				a, b := candidates[i], candidates[i+1]
				if ruled(a) && !ruled(b) && a.Release.Resolution == b.Release.Resolution {
					candidates[i], candidates[i+1] = b, a
					moved = true
				}
			}
		}
	}
	untried := func(list []score.Result) []score.Result {
		return slices.DeleteFunc(list, func(r score.Result) bool {
			return slices.Contains(failed, strings.ToLower(r.Torrent.InfoHash))
		})
	}
	if candidates = untried(candidates); len(candidates) > 0 {
		r, a, l, f, fi, err := p.askAndAttach(ctx, req, candidates)
		if err == nil {
			return r, a, l, f, fi, nil
		}
		silent = err
		for _, r := range candidates {
			failed = append(failed, strings.ToLower(r.Torrent.InfoHash))
		}
	}
	if unheard && ctx.Err() == nil {
		req.patient = true
		if more, _, err := p.candidates(ctx, req); err == nil {
			if more = untried(more); len(more) > 0 {
				p.log.Info("trying releases from the sites that answered late", "anime", req.AnimeID, "episode", req.Episode)
				r, a, l, f, fi, err := p.askAndAttach(ctx, req, more)
				if err == nil {
					return r, a, l, f, fi, nil
				}
				silent = err
				for _, r := range more {
					failed = append(failed, strings.ToLower(r.Torrent.InfoHash))
				}
			}
		}
	}
	if req.InfoHash == "" && ctx.Err() == nil {
		prefs := req.Prefs
		prefs.AllowRaw = req.AllowRaw
		if last := p.finder.lastOnes(foundKey{req.AnimeID, req.Episode, req.Season}, prefs, failed); len(last) > 0 {
			p.log.Info("no normal release delivers, trying the 10-bit H.264 ones", "anime", req.AnimeID, "episode", req.Episode)
			if r, a, l, f, fi, err := p.askAndAttach(ctx, req, last); err == nil {
				return r, a, l, f, fi, nil
			}
		}
	}
	return score.Result{}, nil, nil, torrent.File{}, 0, silent
}

func (p *Playback) askAndAttach(ctx context.Context, req PlayRequest, candidates []score.Result) (
	score.Result, *torrent.Torrent, *torrent.Torrent, torrent.File, int, error,
) {
	magnets := make([]string, len(candidates))
	for i, c := range candidates {
		magnets[i] = c.Torrent.Magnet()
	}
	p.torrent.AskAgain(magnets)
	return p.attachFrom(ctx, req, candidates)
}

func (p *Playback) attachFrom(ctx context.Context, req PlayRequest, candidates []score.Result) (
	score.Result, *torrent.Torrent, *torrent.Torrent, torrent.File, int, error,
) {
	held, err := p.torrent.Live(ctx)
	if err != nil {
		return score.Result{}, nil, nil, torrent.File{}, 0, fmt.Errorf("list downloads: %w", err)
	}

	pending := p.inspectAhead(ctx, req.InfoHash != "", candidates)
	return p.race(ctx, req, candidates, pending, held)
}

type attempt struct {
	index       int
	release     score.Result
	added, live *torrent.Torrent
	file        torrent.File
	fileIndex   int
	alreadyHeld bool
	slow        bool
	err         error
	restore     func(context.Context)
}

func (p *Playback) race(
	ctx context.Context, req PlayRequest, candidates []score.Result,
	pending []chan inspection, held map[string]int,
) (score.Result, *torrent.Torrent, *torrent.Torrent, torrent.File, int, error) {
	var zero score.Result
	stagger := raceStagger
	n := len(candidates)

	raceCtx, cancel := context.WithCancel(ctx)
	defer cancel()

	results := make(chan attempt)
	slots := make(chan struct{}, raceWidth)
	failed := make(chan struct{}, n)
	heard := make([]atomic.Bool, n)
	go func() {
		for i := range n {
			select {
			case <-raceCtx.Done():
				return
			case slots <- struct{}{}:
			}
			go func(i int) {
				defer func() { <-slots }()
				a := p.tryCandidate(raceCtx, ctx, req, candidates[i], pending, held, i, n == 1, &heard[i])
				if a.err != nil {
					failed <- struct{}{}
				}
				select {
				case results <- a:
				case <-raceCtx.Done():
					if a.err == nil && a.alreadyHeld && a.restore != nil {
						a.restore(context.WithoutCancel(ctx))
					}
					if a.err == nil && a.live != nil && !a.alreadyHeld {
						clean := context.WithoutCancel(ctx)
						if ctx.Err() != nil {
							p.afterAbort(func() { p.discard(clean, a.live.ID, a.added.Details.InfoHash) })
						} else {
							p.discard(clean, a.live.ID, a.added.Details.InfoHash)
						}
					}
				}
			}(i)
			select {
			case <-raceCtx.Done():
				return
			case <-failed:
			case <-time.After(stagger):
			}
		}
	}()

	outcomes := make([]*attempt, n)
	commit := func(i int) (score.Result, *torrent.Torrent, *torrent.Torrent, torrent.File, int, error) {
		cancel()
		go p.discardLosers(ctx, outcomes, i)
		o := outcomes[i]
		return o.release, o.added, o.live, o.file, o.fileIndex, nil
	}

	asSharp := func(overSilent bool) (int, bool) {
	next:
		for i := range n {
			o := outcomes[i]
			if o == nil || o.err != nil || overSilent && o.slow {
				continue
			}
			for j := range i {
				if outcomes[j] == nil && (overSilent && heard[j].Load() ||
					lines(candidates[j].Release.Resolution) != lines(o.release.Release.Resolution)) {
					continue next
				}
			}
			p.log.Info("a better release is slow, playing one that is ready", "title", o.release.Torrent.Title)
			return i, true
		}
		return 0, false
	}

	fasterReady := func(i int, waitForBetter bool) (int, bool) {
		res := lines(outcomes[i].release.Release.Resolution)
		for j := range n {
			o := outcomes[j]
			switch {
			case j == i:
			case o == nil:
				if waitForBetter && lines(candidates[j].Release.Resolution) == res {
					return 0, false
				}
			case o.err == nil && !o.slow && lines(o.release.Release.Resolution) == res:
				return j, true
			}
		}
		return 0, false
	}

	slowReady := func(i int) int {
		n := 0
		for _, o := range outcomes {
			if o != nil && o.err == nil && o.slow && lines(o.release.Release.Resolution) == lines(outcomes[i].release.Release.Resolution) {
				n++
			}
		}
		return n
	}

	var patience, quiet, slowWait <-chan time.Time
	waited, quieted, slowWaited := false, false, false
	for received := 0; received < n; {
		var a attempt
		arrived := false
		select {
		case a = <-results:
			received++
			arrived = true
		case <-patience:
			waited, patience = true, nil
			if i, ok := asSharp(false); ok {
				return commit(i)
			}
			continue
		case <-quiet:
			quieted, quiet = true, nil
			if i, ok := asSharp(true); ok {
				return commit(i)
			}
			continue
		case <-slowWait:
			slowWaited, slowWait = true, nil
		case <-ctx.Done():
			go p.discardAborted(ctx, outcomes)
			return zero, nil, nil, torrent.File{}, 0, ctx.Err()
		}
		if arrived {
			outcomes[a.index] = &a
			if a.err == nil && patience == nil && !waited {
				patience, quiet = time.After(racePatience), time.After(raceQuiet)
			}
		}
		for i := range n {
			if outcomes[i] == nil {
				break
			}
			if outcomes[i].err != nil {
				continue
			}
			if outcomes[i].slow {
				if j, ok := fasterReady(i, !slowWaited); ok {
					p.log.Info("the better release is slow, playing a faster one", "title", outcomes[j].release.Torrent.Title)
					return commit(j)
				}
				if !slowWaited {
					if slowReady(i) >= 2 {
						p.log.Info("every ready release is slow, the connection is the limit; playing the best")
						return commit(i)
					}
					if slowWait == nil {
						slowWait = time.After(slowPatience)
					}
					break
				}
			}
			return commit(i)
		}
		if waited || quieted {
			if i, ok := asSharp(!waited); ok {
				return commit(i)
			}
		}
	}
	for i := range n {
		if outcomes[i] != nil && outcomes[i].err == nil {
			return commit(i)
		}
	}

	causes := make([]error, 0, n)
	listed := 0
	for i, o := range outcomes {
		causes = append(causes, o.err)
		listed += candidates[i].Torrent.Seeders
	}
	return zero, nil, nil, torrent.File{}, 0, namingDrive(notDelivered(req.Episode, req.InfoHash != "", causes, listed), p.cacheDir, req.Episode)
}

func lines(resolution string) int {
	n, _ := strconv.Atoi(strings.TrimSuffix(strings.ToLower(resolution), "p"))
	return n
}

func (p *Playback) inUse(ctx context.Context, hash string) bool {
	if p.prefetch == nil {
		return false
	}
	pinned, err := p.prefetch.pinned(ctx, hash)
	return err != nil || pinned || p.prefetch.Claimed(hash)
}

func (p *Playback) discardLosers(ctx context.Context, outcomes []*attempt, winner int) {
	clean := context.WithoutCancel(ctx)
	for _, a := range outcomes {
		if a == nil || a.index == winner || a.err != nil || a.live == nil {
			continue
		}
		if a.alreadyHeld {
			if a.restore != nil {
				a.restore(clean)
			}
			continue
		}
		p.discard(clean, a.live.ID, a.added.Details.InfoHash)
	}
}

var (
	abortGrace = 15 * time.Second
	abortPoll  = 2 * time.Second
	abortLimit = 2 * time.Minute
)

func (p *Playback) afterAbort(run func()) {
	time.Sleep(abortGrace)
	for end := time.Now().Add(abortLimit); time.Now().Before(end); time.Sleep(abortPoll) {
		p.yieldMu.Lock()
		busy := p.starting > 0
		p.yieldMu.Unlock()
		if !busy {
			break
		}
	}
	run()
}

func (p *Playback) discardCutOff(asked context.Context, hash string) {
	clean := context.WithoutCancel(asked)
	discard := func() {
		held, err := p.torrent.Live(clean)
		if id, ok := held[strings.ToLower(hash)]; err == nil && ok {
			p.discard(clean, id, hash)
		}
	}
	if asked.Err() != nil {
		p.afterAbort(discard)
		return
	}
	discard()
}

func (p *Playback) discardAborted(ctx context.Context, outcomes []*attempt) {
	clean := context.WithoutCancel(ctx)
	var begun []*attempt
	for _, a := range outcomes {
		if a == nil || a.err != nil || a.live == nil {
			continue
		}
		if !a.alreadyHeld {
			begun = append(begun, a)
		} else if a.restore != nil {
			a.restore(clean)
		}
	}
	if len(begun) == 0 {
		return
	}
	p.afterAbort(func() {
		for _, a := range begun {
			p.discard(clean, a.live.ID, a.added.Details.InfoHash)
		}
	})
}

func (p *Playback) tryCandidate(
	ctx, asked context.Context, req PlayRequest, release score.Result,
	pending []chan inspection, held map[string]int, index int, alone bool, heard *atomic.Bool,
) attempt {
	fail := func(err error) attempt {
		p.dropStage(req.AnimeID, req.Episode, index)
		return attempt{index: index, err: err}
	}
	title := release.Torrent.Title

	p.setStage(req.AnimeID, req.Episode, index, Stage{Step: "files", Release: title})
	picked := req.InfoHash != ""
	added, err := p.awaitInspect(ctx, pending, index, picked, release.Torrent.Magnet())
	if err != nil {
		p.log.Warn("release unusable, trying the next", "title", release.Torrent.Title, "err", err)
		return fail(fmt.Errorf("inspect torrent: %w", err))
	}
	if title == "" {
		title = added.Details.Name
		release.Torrent.Title = title
	}
	heldID, alreadyHeld := held[strings.ToLower(added.Details.InfoHash)]
	unclaim := func() {}
	if p.prefetch != nil {
		unclaim = p.prefetch.claimWhile(added.Details.InfoHash)
	}
	defer unclaim()

	file, fileIndex, err := automaticFile(added.Details.Files, release)
	if err != nil {
		p.log.Warn("release has no file to play for the episode", "title", added.Details.Name, "err", err)
		return fail(fmt.Errorf("%w: %q", err, added.Details.Name))
	}

	var restore func(context.Context)
	if alreadyHeld && heldID > 0 {
		if before, err := p.torrent.Stats(ctx, heldID); err == nil {
			wasPaused := before.State == "paused"
			wasIncluded := fileIndex < len(before.FileIncluded) && before.FileIncluded[fileIndex]
			id := heldID
			restore = func(ctx context.Context) {
				if !wasIncluded && !p.playingFile(ctx, added.Details.InfoHash, fileIndex) {
					if err := p.torrent.IncludeFile(ctx, id, fileIndex, false); err != nil {
						p.log.Debug("leave the held release as it was", "torrent", id, "err", err)
					}
				}
				if wasPaused && !p.inUse(ctx, added.Details.InfoHash) {
					if err := p.torrent.Pause(ctx, id); err != nil {
						p.log.Debug("pause the held release again", "torrent", id, "err", err)
					}
				}
			}
		}
	}

	live, err := p.torrent.Add(ctx, release.Torrent.Magnet(), file)
	if err != nil {
		if ctx.Err() != nil && !alreadyHeld {
			unclaim()
			go p.discardCutOff(asked, added.Details.InfoHash)
		}
		return fail(fmt.Errorf("add torrent: %w", err))
	}
	if err := p.torrent.Start(ctx, live.ID); err != nil {
		p.log.Debug("resume download", "torrent", live.ID, "err", err)
	}

	p.setStage(req.AnimeID, req.Episode, index, Stage{Step: "data", Release: title})
	quiet := p.report(ctx, live.ID, func(s torrent.Stats) {
		if s.Received() > 0 {
			heard.Store(true)
		}
		p.setStage(req.AnimeID, req.Episode, index, arriving(title, s))
	})
	err = nil
	if !picked && !alone {
		err = p.torrent.WaitLive(ctx, live.ID, engineReadyDeadline)
	}
	started := time.Now()
	if err == nil {
		err = p.warmed(ctx, live.ID, fileIndex, picked)
	}
	quiet()
	if err != nil {
		if ctx.Err() != nil {
			p.log.Info("release stopped, another one won", "title", release.Torrent.Title)
		} else {
			p.log.Warn("release is not delivering, trying the next",
				"title", release.Torrent.Title, "seeders", release.Torrent.Seeders, "err", err)
		}
		if !alreadyHeld {
			unclaim()
			drop := func() { p.discard(context.WithoutCancel(ctx), live.ID, added.Details.InfoHash) }
			if asked.Err() != nil {
				go p.afterAbort(drop)
			} else {
				drop()
			}
		} else if restore != nil {
			unclaim()
			restore(context.WithoutCancel(ctx))
		}
		return fail(fmt.Errorf("no data from the swarm: %w", err))
	}
	slow := false
	if !picked && !alone {
		rate, need := p.pace(ctx, live.ID, file, release.RuntimeMinutes, time.Since(started))
		slow = rate < need
		if slow {
			p.setStage(req.AnimeID, req.Episode, index, Stage{Step: "slow", Release: title})
			p.log.Info("release downloads slower than it plays",
				"title", title, "kbps", int(rate/1024), "need", int(need/1024), "seeders", release.Torrent.Seeders)
		}
	}
	return attempt{
		index: index, release: release, added: added, live: live,
		file: file, fileIndex: fileIndex, alreadyHeld: alreadyHeld, slow: slow, restore: restore,
	}
}

var (
	paceSample   = 3 * time.Second
	paceFactor   = 1.0
	slowPatience = 10 * time.Second
	fewPeers     = 4
)

func (p *Playback) pace(ctx context.Context, id int, file torrent.File, runtime int, took time.Duration) (rate, need float64) {
	if runtime <= 0 {
		runtime = 24
	}
	need = paceFactor * float64(file.Length) / float64(runtime*60)
	first, err := p.torrent.Stats(ctx, id)
	if err != nil || first.Finished || first.Peers() >= fewPeers {
		return need, need
	}
	if took > 0 {
		rate = float64(2<<20) / took.Seconds()
	}
	if first.Live != nil {
		rate = max(rate, first.Live.BytesPerSecond())
	}
	if rate >= need {
		return rate, need
	}
	select {
	case <-ctx.Done():
		return need, need
	case <-time.After(paceSample):
	}
	second, err := p.torrent.Stats(ctx, id)
	if err != nil || second.Finished || second.Peers() >= fewPeers {
		return need, need
	}
	return max(rate, float64(second.Received()-first.Received())/paceSample.Seconds()), need
}

func (p *Playback) LetGo(ctx context.Context, animeID, episode int) {
	if err := p.store.UnpinEpisode(ctx, animeID, epKey(episode)); err != nil {
		p.log.Warn("unpin", "anime", animeID, "episode", episode, "err", err)
		return
	}
	var claimed func(string) bool
	if p.prefetch != nil {
		claimed = p.prefetch.Claimed
	}
	dropSuperseded(ctx, p.store, p.torrent, p.log, animeID, epKey(episode), claimed)
}

func (p *Playback) LeftToQueue(ctx context.Context, animeID, episode int) {
	p.LetGo(ctx, animeID, episode)
	p.resumeYielded(ctx)
}

func (p *Playback) Suspend(ctx context.Context, animeID, episode int) {
	if p.torrent == nil || animeID == 0 || episode <= 0 {
		return
	}
	defer p.autoDelete(animeID)
	defer p.resumeYielded(context.WithoutCancel(ctx))
	if p.inBrowser(animeID, episode) {
		return
	}
	p.LetGo(ctx, animeID, episode)

	hash, _, err := p.store.CachedFile(ctx, animeID, epKey(episode))
	if err != nil || hash == "" {
		return
	}

	live, err := p.torrent.Live(ctx)
	if err != nil {
		return
	}
	id, ok := live[strings.ToLower(hash)]
	if !ok {
		return
	}

	if stats, err := p.torrent.Stats(ctx, id); err == nil && stats.Finished {
		return
	}

	if p.prefetch != nil {
		if pinned, err := p.prefetch.pinned(ctx, hash); err != nil || pinned {
			return
		}
	}
	if p.queue.Stopped() {
		p.queue.setAside([]string{hash})
	} else if global, err := p.store.Prefs(ctx, 0); err == nil && global.Bool("cache.prefetch_full") {
		p.log.Info("download left running to finish the episode",
			"anime", animeID, "episode", episode)
		return
	}
	if p.startingShow(animeID) {
		p.yieldMu.Lock()
		if p.leftBehind == nil {
			p.leftBehind = map[int][]string{}
		}
		p.leftBehind[animeID] = append(p.leftBehind[animeID], hash)
		p.yieldMu.Unlock()
		return
	}
	if p.prefetch != nil && p.prefetch.Claimed(hash) {
		return
	}
	if err := p.torrent.Pause(ctx, id); err != nil {
		p.log.Debug("pause download", "torrent", id, "err", err)
		return
	}
	p.log.Info("download paused, nothing watching it", "anime", animeID, "episode", episode)
}

func (p *Playback) Opened(ctx context.Context, animeID, episode int) {
	p.ClearStage(animeID, episode)
	p.pauseLeftBehind(ctx, animeID, episode)
}

func (p *Playback) pauseLeftBehind(ctx context.Context, animeID, episode int) {
	if p.startingShow(animeID) {
		return
	}
	p.yieldMu.Lock()
	left := p.leftBehind[animeID]
	delete(p.leftBehind, animeID)
	p.yieldMu.Unlock()
	if len(left) == 0 {
		return
	}
	now, _, err := p.store.CachedFile(ctx, animeID, epKey(episode))
	if err != nil {
		return
	}
	live, err := p.torrent.Live(ctx)
	if err != nil {
		return
	}
	for _, hash := range left {
		id, ok := live[strings.ToLower(hash)]
		if !ok || strings.EqualFold(hash, now) || p.inUse(ctx, hash) {
			continue
		}
		if stats, err := p.torrent.Stats(ctx, id); err != nil || stats.Finished || stats.State == "paused" {
			continue
		}
		if err := p.torrent.Pause(ctx, id); err != nil {
			p.log.Debug("pause the episode left for the next one", "torrent", id, "err", err)
			continue
		}
		p.log.Info("download paused, the next episode took its place", "anime", animeID, "torrent", id)
	}
}

func (p *Playback) Yield(ctx context.Context, animeID, episode int) { p.yield(ctx, animeID, episode) }

func (p *Playback) yield(ctx context.Context, animeID, episode int) {
	if p.torrent == nil || !p.yieldWanted(ctx, animeID, episode) {
		return
	}
	entries, err := p.store.CacheEntries(ctx)
	if err != nil {
		return
	}
	live, err := p.torrent.Live(ctx)
	if err != nil {
		return
	}
	paused, inUse := map[string]bool{}, map[string]bool{}
	for _, e := range entries {
		if e.Pinned || e.AnimeID != nil && p.startingShow(*e.AnimeID) {
			inUse[strings.ToLower(e.InfoHash)] = true
		}
	}
	for _, e := range entries {
		hash := strings.ToLower(e.InfoHash)
		if e.Complete || inUse[hash] || e.Kept || e.AnimeID == nil || *e.AnimeID == animeID || paused[hash] {
			continue
		}
		id, ok := live[hash]
		if !ok {
			continue
		}
		if stats, err := p.torrent.Stats(ctx, id); err != nil || stats.Finished || stats.State == "paused" {
			continue
		}
		if err := p.torrent.Pause(ctx, id); err != nil {
			continue
		}
		paused[hash] = true
		p.log.Info("paused a background download for the episode starting", "torrent", id, "title", e.Title)
	}
	p.yieldMu.Lock()
	for hash := range paused {
		p.yielded = append(p.yielded, hash)
	}
	p.yieldMu.Unlock()
}

func (p *Playback) yieldWanted(ctx context.Context, animeID, episode int) bool {
	if prefs, err := p.store.Prefs(ctx, 0); err == nil && prefs.String("downloads.while_watching") == "continue" {
		return false
	}
	hash, index, _ := p.store.CachedFile(ctx, animeID, epKey(episode))
	if hash == "" {
		return true
	}
	return !p.whole(ctx, hash, index)
}

func (p *Playback) ResumeYielded(ctx context.Context) { p.resumeYielded(ctx) }

func (p *Playback) resumeYielded(ctx context.Context) {
	p.yieldMu.Lock()
	busy := p.starting > 0
	p.yieldMu.Unlock()
	if busy {
		return
	}
	if entries, err := p.store.CacheEntries(ctx); err == nil {
		for _, e := range entries {
			if e.Pinned && !e.Complete {
				return
			}
		}
	}
	p.yieldMu.Lock()
	none := len(p.yielded) == 0
	p.yieldMu.Unlock()
	if none {
		return
	}
	live, err := p.torrent.Live(ctx)
	if err != nil {
		return
	}
	p.yieldMu.Lock()
	hashes := p.yielded
	p.yielded = nil
	p.yieldMu.Unlock()
	for _, hash := range hashes {
		if p.prefetch != nil && p.prefetch.pausedByUser(hash) {
			continue
		}
		if id, ok := live[hash]; ok {
			if err := p.torrent.Start(ctx, id); err != nil {
				p.log.Debug("resume background download", "torrent", id, "err", err)
			}
		}
	}
}

func (p *Playback) handBack(ctx context.Context, req PlayRequest, hash string) {
	if p.prefetch.HandBack(req.AnimeID, req.Episode, hash) {
		return
	}
	live, err := p.torrent.Live(ctx)
	if err != nil {
		return
	}
	if id, ok := live[strings.ToLower(hash)]; ok {
		discardUnclaimed(ctx, p.store, p.torrent, p.log, id, hash)
	}
}

func (p *Playback) discard(ctx context.Context, id int, hash string) {
	if p.prefetch != nil && p.prefetch.Claimed(hash) {
		p.log.Info("leaving a release another download is using", "torrent", id)
		return
	}
	discardUnclaimed(ctx, p.store, p.torrent, p.log, id, hash)
}

func discardUnclaimed(ctx context.Context, st *store.Store, tc *torrent.Client, log *slog.Logger, id int, hash string) {
	if st.TorrentClaimed(ctx, hash) || st.TorrentFinishedOrKept(ctx, hash) {
		return
	}
	if err := tc.Delete(ctx, id); err != nil {
		log.Warn("remove abandoned release", "torrent", id, "err", err)
		return
	}
	if err := st.DropTorrentCache(ctx, strings.ToLower(hash)); err != nil {
		log.Warn("forget abandoned release", "torrent", id, "err", err)
	}
	log.Info("abandoned release removed", "torrent", id)
}

func (p *Playback) candidates(ctx context.Context, req PlayRequest) (list []score.Result, unheard bool, err error) {
	req.Prefs.AllowRaw = req.AllowRaw

	if req.InfoHash != "" {
		if r, ok := p.finder.remembered(foundKey{req.AnimeID, req.Episode, req.Season}, req.InfoHash); ok {
			return []score.Result{r}, false, nil
		}
	}

	search := Request{
		AnimeID: req.AnimeID,
		Episode: req.Episode,
		Season:  req.Season,
		Prefs:   req.Prefs,
		Raws:    true,
	}
	first, hurry := ctx, req.InfoHash == "" && !req.patient
	if hurry {
		first = indexer.Hurried(ctx)
	}
	found, err := p.finder.Find(first, search)
	settled := found.Best != nil && !found.Best.Fallback && score.Ideal(*found.Best, req.Prefs)
	unheard = hurry && err == nil && found.Problem != ""
	if unheard && !settled {
		unheard = false
		found, err = p.finder.Find(ctx, search)
	}
	if req.InfoHash != "" && ctx.Err() == nil {
		for _, r := range found.Results {
			if strings.EqualFold(r.Torrent.InfoHash, req.InfoHash) {
				return []score.Result{r}, false, nil
			}
		}
		p.log.Info("no search lists the picked release, trying it by its hash",
			"anime", req.AnimeID, "episode", req.Episode, "hash", req.InfoHash, "err", err)
		return []score.Result{p.finder.byHash(ctx, req.AnimeID, req.Episode, req.Season, req.InfoHash)}, false, nil
	}
	if err != nil {
		return nil, false, err
	}

	if found.Best == nil {
		aired, airsAt := p.store.EpisodeAired(ctx, req.AnimeID, req.Episode)
		if packs := score.SpecialPacks(found.Results, req.Prefs); aired && len(packs) > 0 {
			p.log.Info("the special is only inside season packs, looking in them", "anime", req.AnimeID, "episode", req.Episode, "packs", len(packs))
			return packs[:min(len(packs), maxAttempts)], false, nil
		}
		return nil, false, noRelease(found, req, aired, airsAt)
	}

	best := found.toTry()
	if unheard {
		best = slices.DeleteFunc(best, func(r score.Result) bool {
			return lines(r.Release.Resolution) != lines(found.Best.Release.Resolution)
		})
	}
	failed := func(r score.Result) bool { return p.torrent.JustFailed(r.Torrent.Magnet()) }
	if !slices.ContainsFunc(best, func(r score.Result) bool { return !failed(r) }) {
		if unheard {
			req.patient = true
			return p.candidates(ctx, req)
		}
		var next []score.Result
		for _, r := range found.Results {
			if r.AutoPick && !failed(r) && len(next) < maxAttempts {
				next = append(next, r)
			}
		}
		if len(next) > 0 {
			p.log.Info("the best releases just failed, trying the ones after them", "anime", req.AnimeID, "episode", req.Episode)
			return next, unheard, nil
		}
	}
	return best, unheard, nil
}

const maxAttempts = 4

func (found Candidates) toTry() []score.Result {
	out := []score.Result{*found.Best}
	for _, r := range found.Results {
		if len(out) >= maxAttempts {
			break
		}
		if r.Torrent.InfoHash != found.Best.Torrent.InfoHash && r.AutoPick {
			out = append(out, r)
		}
	}
	return out
}

type NoRelease struct {
	Episode  int
	Found    int
	RawOnly  bool
	OldRaw   bool
	RawTitle string

	Unaired bool
	AirsAt  int64
	message string

	unanswered bool
}

func (e *NoRelease) Error() string { return e.message }

type PlayerFailed struct{ Err error }

func (e *PlayerFailed) Error() string { return e.Err.Error() }
func (e *PlayerFailed) Unwrap() error { return e.Err }

func airsIn(at int64) string {
	if at <= 0 {
		return ""
	}
	d := time.Until(time.Unix(at, 0))
	switch {
	case d <= 0:
		return ""
	case d < time.Hour:
		return "; it airs in " + count(max(1, int(d.Minutes())), "minute")
	case d < 24*time.Hour:
		return "; it airs in " + count(int(d.Hours()+0.5), "hour")
	}
	return "; it airs in " + count(int(d.Hours()/24+0.5), "day")
}

func count(n int, unit string) string {
	return fmt.Sprintf("%d %s%s", n, unit, plural(n))
}

func onlyOtherAudio(results []score.Result) bool {
	return !slices.ContainsFunc(results, func(r score.Result) bool {
		preferences, _ := whyBlocked([]score.Result{r})
		return preferences > 0 && slices.ContainsFunc(r.Rejections, func(left score.Rejection) bool { return left.Rule != "audio" })
	})
}

func otherAudioOnly(req PlayRequest, blocked int) string {
	if req.Prefs.Audio == "dub" {
		return fmt.Sprintf("no English dub found for episode %d, only %s without one: "+
			"pick one by hand, or switch this show to Japanese", req.Episode, count(blocked, "release"))
	}
	return fmt.Sprintf("episode %d was found only as a dub, without Japanese audio: "+
		"pick a release by hand, or switch this show to English", req.Episode)
}

func noRelease(found Candidates, req PlayRequest, aired bool, airsAt int64) error {
	out := &NoRelease{Episode: req.Episode, Unaired: !aired, AirsAt: airsAt, unanswered: found.Problem != ""}
	results := slices.Clone(found.Results)
	for i, r := range results {
		if !r.RejectedOnlyAsRaw() {
			continue
		}
		if left := r.BlockedAsRaw(req.Prefs); len(left) > 0 {
			results[i].Rejections = left
		} else if out.RawTitle == "" {
			out.RawTitle = r.Torrent.Title
			out.OldRaw = !r.Torrent.Published.IsZero() && time.Since(r.Torrent.Published) > releaseSoon
		}
	}
	blocked, unshared := whyBlocked(results)
	out.Found = blocked + unshared
	out.RawOnly = out.RawTitle != "" && blocked == 0
	silent := ""
	if found.Problem != "" {
		silent = ". Not every release site answered: " + found.Problem
	}

	switch {
	case out.Unaired:
		out.message = fmt.Sprintf("episode %d has not aired yet%s", req.Episode, airsIn(airsAt))
	case out.RawOnly && out.OldRaw:
		out.message = fmt.Sprintf("episode %d was found only as a raw broadcast, without subtitles", req.Episode)
	case out.RawOnly:
		out.message = fmt.Sprintf(
			"episode %d is out as a raw broadcast, but no subtitled release yet; "+
				"subs usually follow within a few hours", req.Episode)
	case blocked > 0 && onlyOtherAudio(results):
		out.message = otherAudioOnly(req, blocked) + silent
	case blocked > 0:
		out.message = fmt.Sprintf(
			"found %s for episode %d, but none met your quality or audio preferences: "+
				"pick one by hand or change the settings", count(blocked, "release"), req.Episode)
	case unshared > 0:
		out.message = fmt.Sprintf("nobody is sharing a usable copy of episode %d right now%s", req.Episode, silent)
	default:
		out.message = fmt.Sprintf("no release found for episode %d%s", req.Episode, silent)
	}
	return out
}

func whyBlocked(results []score.Result) (preferences, unshared int) {
	for _, r := range results {
		wrong, preference := len(r.Rejections) == 0, false
		for _, rejection := range r.Rejections {
			switch rejection.Rule {
			case "wrong show", "wrong film":
				wrong = true
			case "audio", "avoided", "size", "hi10p":
				preference = true
			}
		}
		switch {
		case wrong:
		case preference:
			preferences++
		default:
			unshared++
		}
	}
	return preferences, unshared
}

func (p *Playback) playingFile(ctx context.Context, hash string, index int) bool {
	entries, _ := p.store.CacheEntries(ctx)
	return slices.ContainsFunc(entries, func(e store.CacheEntry) bool {
		return e.Pinned && strings.EqualFold(e.InfoHash, hash) && e.FileIndex == index
	})
}

func (p *Playback) WithStreams(open func(animeID, episode int) bool) *Playback {
	p.streamed = open
	return p
}

func (p *Playback) inBrowser(animeID, episode int) bool {
	return p.streamed != nil && p.streamed(animeID, episode)
}

func (p *Playback) InWindow(animeID, episode int) bool { return p.windowPlays(animeID, episode) }

func (p *Playback) windowPlays(animeID, episode int) bool {
	p.turn.mu.Lock()
	defer p.turn.mu.Unlock()
	ep := p.trackEp.Load()
	return p.turn.running != 0 && p.turn.running == p.trackGen.Load() &&
		int(int32(ep>>32)) == animeID && int(int32(uint32(ep))) == episode
}

var leadingGroup = regexp.MustCompile(`^\[([^\]]+)\]`)

func keptDelay(kept, title string) float64 {
	var saved struct {
		Group string  `json:"group"`
		Delay float64 `json:"delay"`
	}
	group := leadingGroup.FindStringSubmatch(title)
	if group == nil || json.Unmarshal([]byte(kept), &saved) != nil || saved.Group != group[1] {
		return 0
	}
	return saved.Delay
}

func (p *Playback) launch(ctx context.Context, req PlayRequest, s *Session) (failed error) {
	opts := player.Options{
		URL:          s.StreamURL,
		Title:        s.Title,
		StartAt:      s.StartAt,
		Audio:        req.Prefs.Audio,
		SubLanguages: req.Prefs.SubLanguages,
		Follows:      req.auto,
	}
	if title := p.shownAs(ctx, req.AnimeID, req.Episode); title != "" {
		opts.Title = title
	}
	if s.LocalPath != "" {
		opts.URL = s.LocalPath
	}

	held, replaces := s.InfoHash == "" || p.playingFile(ctx, s.InfoHash, s.FileIndex), false
	defer func() {
		if failed == nil || held && !replaces || p.inBrowser(req.AnimeID, req.Episode) {
			return
		}
		if err := p.store.UnpinEpisode(context.WithoutCancel(ctx), req.AnimeID, epKey(req.Episode)); err != nil {
			p.log.Warn("unpin", "anime", req.AnimeID, "episode", req.Episode, "err", err)
		}
	}()
	if err := ctx.Err(); err != nil {
		return err
	}
	run := desktopRun{animeID: req.AnimeID, episode: req.Episode, season: req.Season,
		hash: s.InfoHash, file: s.FileIndex, startAt: s.StartAt, byDefault: !p.browserChosen(ctx)}
	if s.InfoHash != "" {
		var err error
		if p.inBrowser(req.AnimeID, req.Episode) {
			err = p.store.PinBeside(ctx, s.InfoHash, s.FileIndex)
		} else {
			err = p.store.PinPlaying(ctx, req.AnimeID, epKey(req.Episode), s.InfoHash, s.FileIndex)
		}
		if err != nil {
			p.log.Warn("pin playing episode", "anime", req.AnimeID, "err", err)
		}
	}

	prefs, _ := p.store.Prefs(ctx, req.AnimeID)
	opts.Anime4K = prefs.Bool("playback.anime4k")
	opts.Anime4KMode = prefs.String("playback.anime4k_mode")
	opts.Anime4KSize = prefs.String("playback.anime4k_size")
	opts.Sound = sound.Options{
		Voice: prefs.String("playback.voice"), Night: prefs.Bool("playback.night"),
		Headphones: prefs.Bool("playback.headphones"), Mono: prefs.Bool("playback.mono"),
		Boost: prefs.String("playback.boost"),
	}
	opts.SubLook = prefs.String("subtitle.look")
	opts.SubRaise = prefs.Bool("subtitle.raise")
	opts.SubDelay = keptDelay(prefs.String("subtitle.delay"), s.Title)
	opts.SoftwareDecode = !prefs.Bool("playback.mpv_hwdec")
	opts.Deband = prefs.Bool("playback.mpv_deband")
	opts.Soften = prefs.Bool("playback.soften_flashing")
	opts.GPUUpscale = prefs.Bool("playback.gpu_upscale")
	opts.GPUHDR = prefs.Bool("playback.gpu_hdr")

	info, err := p.probe(ctx, req.AnimeID, opts.URL)
	if err != nil {
		return err
	}
	opts.SubTrack = subtitleTrack(info, req, prefs)
	run.auto, run.prefs = p.autoSkip(ctx, req, prefs), prefs
	if info != nil {
		run.length = int(info.Duration)
	}

	if run.skips, run.chapters, run.asked = p.skipRanges(ctx, req, info, prefs); len(run.skips) > 0 {
		run.ending = player.EndingStart(run.skips)
		opts.SkipRanges = run.auto.Skipped(run.skips)
		opts.AutoSkip = len(opts.SkipRanges) > 0

		if len(player.From(run.skips, "chapters")) < len(run.skips) {
			path := filepath.Join(p.cacheDir, fmt.Sprintf("chapters-%d-%d.ini", req.AnimeID, req.Episode))
			if err := writeChapters(path, run.skips, info); err == nil {
				opts.ChaptersFile = path
			}
			go pruneChapterFiles(p.cacheDir, time.Now())
		}
	}

	if err := ctx.Err(); err != nil {
		return err
	}
	name, pl := p.external(ctx)
	if pl == nil {
		return fmt.Errorf("no desktop player")
	}
	p.turn.launching.Lock()
	defer p.turn.launching.Unlock()
	if req.auto && (ctx.Err() != nil || p.trackGen.Load() != req.after) {
		return errTakenOver
	}
	replaces = p.windowPlays(req.AnimeID, req.Episode)
	if p.player != nil && p.player != pl {
		p.player.Stop()
	}
	for _, other := range p.players {
		if other != pl {
			other.Stop()
		}
	}
	p.trackEp.Store(uint64(uint32(req.AnimeID))<<32 | uint64(uint32(req.Episode)))
	run.name, run.gen = name, p.trackGen.Add(1)
	if err := pl.Play(ctx, opts); err != nil {
		return &PlayerFailed{Err: err}
	}
	p.advanceErr.Store(nil)
	s.Player = name
	done := make(chan struct{})
	p.turn.opened(run.gen, &openedEpisode{session: *s, audio: req.Prefs.Audio, done: done})
	p.holdQueue(ctx, outsideID(req.AnimeID, req.Episode, run.gen), s)
	p.turn.tracks.Go(func() {
		defer close(done)
		p.track(pl, run)
	})
	return nil
}

func (p *Playback) skipRanges(ctx context.Context, req PlayRequest, info *transcode.MediaInfo, prefs store.Prefs) (ranges, chapters []player.SkipRange, asked <-chan struct{}) {
	duration := 0
	if info != nil {
		duration = int(info.Duration)
		names := player.SkipNames(prefs.String("playback.skip_chapters"))
		for _, c := range info.Chapters {
			if kind := player.ChapterKind(c.Kind, c.Title, names); kind != "" {
				chapters = append(chapters, player.SkipRange{Kind: kind, Start: c.Start, End: c.End, Source: "chapters"})
			}
		}
	}
	asked = p.askSkips(ctx, req.AnimeID, req.Episode, duration, chapters, prefs)
	return p.knownSkips(ctx, req.AnimeID, req.Episode, duration, chapters), chapters, asked
}

func writeChapters(path string, ranges []player.SkipRange, info *transcode.MediaInfo) error {
	if info == nil {
		return player.WriteChapters(path, ranges, 0)
	}
	return player.WriteChapters(path, ranges, float64(int(info.Duration)), info.Chapters...)
}

func (p *Playback) autoSkip(ctx context.Context, req PlayRequest, prefs store.Prefs) player.AutoSkip {
	a := player.AutoSkip{
		Opening: prefs.SkipMode("playback.autoskip_op") == store.SkipAuto,
		Ending:  prefs.SkipMode("playback.autoskip_ed") == store.SkipAuto,
		Recap:   prefs.Bool("playback.autoskip_recap"), Preview: prefs.Bool("playback.autoskip_preview"),
	}
	if prefs.Bool("playback.skip_keep_bookends") {
		total, _ := p.store.EpisodeCount(ctx, req.AnimeID)
		if req.Episode == 1 || total > 0 && req.Episode == total && p.store.Finished(ctx, req.AnimeID) {
			a.Opening, a.Ending = false, false
		}
	}
	return a
}

func (p *Playback) track(pl Player, run desktopRun) {
	const saveEvery = 5 * time.Second
	defer p.freeQueue(outsideID(run.animeID, run.episode, run.gen))
	defer p.turn.closed(run.gen)

	animeID, episode := run.animeID, run.episode
	var last, lastPresence, lastMove time.Time
	var reported, positioned, paused, readied bool

	var played, lastPos, lastDur float64
	const maxStep = 5.0
	saved := math.Inf(-1)
	keep := func(ev player.Event) {
		if ev.Duration <= 0 {
			ev.Duration = lastDur
		}
		if p.save(animeID, episode, ev, played, run.ending) && !reported {
			reported = true
			p.watched(animeID, episode)
		}
		played, saved, last = 0, ev.Position, time.Now()
	}
	kept := func() bool { return played < 1 && math.Abs(lastPos-saved) < 1 }

	for ev := range pl.Events() {
		if p.trackGen.Load() != run.gen {
			finished := positioned && !kept() && p.save(animeID, episode,
				player.Event{Kind: player.EventExit, Position: lastPos, Duration: lastDur}, played, run.ending) && !reported
			if cur := p.trackEp.Load(); cur != 0 && cur != uint64(uint32(animeID))<<32|uint64(uint32(episode)) && !p.inBrowser(animeID, episode) {
				ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
				p.LetGo(ctx, animeID, episode)
				cancel()
			}
			if finished {
				p.watched(animeID, episode)
			}
			return
		}
		switch ev.Kind {
		case player.EventPause:
			paused = ev.Paused
			if ev.Duration > 0 {
				lastDur = ev.Duration
			}
			p.presence.Report(context.Background(), animeID, episode, lastPos, lastDur, paused, false, true)
			if paused {
				p.turn.stillThere()
				if positioned && !kept() {
					keep(player.Event{Position: lastPos, Duration: lastDur})
				}
			}
		case player.EventPosition:
			if positioned && run.jumped(lastPos, ev.Position, time.Since(lastMove)) {
				p.turn.stillThere()
			}
			positioned, lastMove = true, time.Now()
			if step := ev.Position - lastPos; step > 0 && step <= maxStep {
				played += step
			}
			lastPos = ev.Position
			if ev.Duration > 0 {
				lastDur = ev.Duration
			}
			if now := time.Now(); now.Sub(lastPresence) >= time.Second {
				lastPresence = now
				p.presence.Report(context.Background(), animeID, episode, ev.Position, lastDur, paused || ev.Paused, false, true)
			}

			if time.Since(last) < saveEvery && (!paused || kept()) {
				continue
			}
			keep(ev)
			p.lateSkips(pl, &run)
			if !readied {
				readied = p.readyAhead(run, ev.Position, lastDur)
			}

		case player.EventEnd, player.EventExit:
			p.presence.Stop()
			if ev.Position == 0 {
				ev.Position = lastPos
			}
			ended := ev.Reason == "eof" && (!positioned || reachedEnd(ev.Position, lastDur, run.ending))
			if ended && lastDur > 0 {
				ev.Position, ev.Duration = lastDur, lastDur
			}
			lastPos = ev.Position
			if (positioned || ev.Position > 0) && (ended || !kept()) {
				keep(ev)
			}
			if !reported && !positioned && ended {
				p.watched(animeID, episode)
			}
			p.turn.closed(run.gen)
			ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
			p.Suspend(ctx, animeID, episode)
			cancel()

			if p.trackGen.Load() != run.gen {
				return
			}
			switch {
			case ended && ev.Kind == player.EventEnd:
				if run.byDefault && p.browserChosen(context.Background()) {
					return
				}
				p.advance(animeID, episode, run.season)
			case ev.Reason == "error" && !positioned:
				p.say(run.name + " couldn't open the episode. Try again, or play it in the browser.")
			case ev.Reason == "error" || ev.Reason == "eof":
				p.log.Warn("the episode stopped before its end", "anime", animeID, "episode", episode, "at", ev.Position, "of", lastDur)
				p.say("The episode stopped before its end. Play it again to go on.")
			}
			return
		}
	}
}

func (p *Playback) advance(animeID, episode, season int) {
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Minute)
	defer cancel()
	after := p.trackGen.Load()
	free, done := p.turn.wait(cancel)
	defer done()
	if !free {
		return
	}

	prefs, err := p.store.Prefs(ctx, animeID)
	if err != nil || !prefs.Bool("playback.autonext") {
		return
	}
	limit := stillLimit(prefs)

	picks, _, err := p.store.PlayOrder(ctx, animeID, episode, 1)
	if err != nil || len(picks) == 0 {
		return
	}
	next := picks[0]
	if next.AnimeID != animeID {
		if prefs, err = p.store.Prefs(ctx, next.AnimeID); err != nil {
			return
		}
		season = 0
	}

	if !p.turn.goOn(limit, StillWatching{AnimeID: next.AnimeID, Episode: next.Episode, Title: p.store.ShownTitle(ctx, next.AnimeID)}) {
		p.log.Info("no sign of anyone, asking before the next episode", "anime", next.AnimeID, "episode", next.Episode)
		press := fmt.Sprintf("Press Episode %d in the episode list", next.Episode)
		if name := p.shownAs(ctx, next.AnimeID, next.Episode); next.AnimeID != animeID && name != "" {
			press = "Open " + name
		}
		p.turn.mu.Lock()
		defer p.turn.mu.Unlock()
		if ctx.Err() == nil {
			p.say(fmt.Sprintf("Yoru stopped after %d episodes untouched. %s to go on.", limit, press))
		}
		return
	}
	p.log.Info("advancing to next episode", "anime", next.AnimeID, "episode", next.Episode)

	if _, err := p.Start(ctx, PlayRequest{
		AnimeID:  next.AnimeID,
		Episode:  next.Episode,
		Season:   season,
		External: true,
		Prefs:    prefsFromSettings(prefs),
		auto:     true,
		after:    after,

		AudioChosen: p.SavedAudio(ctx, next.AnimeID, next.Episode),
	}); err != nil && (errors.Is(err, errTakenOver) || errors.Is(ctx.Err(), context.Canceled)) {
		p.log.Info("something else was started, leaving the next episode", "anime", next.AnimeID, "episode", next.Episode)
		if now, episode, _ := p.External(); (now != next.AnimeID || episode != next.Episode) && !p.startingShow(next.AnimeID) {
			p.Suspend(context.WithoutCancel(ctx), next.AnimeID, next.Episode)
		}
	} else if err != nil {
		p.log.Warn("auto-advance", "anime", next.AnimeID, "episode", next.Episode, "err", err)
		name := fmt.Sprintf("Episode %d", next.Episode)
		if next.AnimeID != animeID {
			name = cmp.Or(p.shownAs(ctx, next.AnimeID, next.Episode), name)
		}
		p.say(fmt.Sprintf("%s didn't start: %v", name, err))
	}
}

func (p *Playback) External() (animeID, episode int, failed string) {
	ep := p.trackEp.Load()
	if msg := p.advanceErr.Load(); msg != nil {
		failed = *msg
	}
	return int(int32(ep >> 32)), int(int32(uint32(ep))), failed
}

func (p *Playback) watched(animeID, episode int) {
	if p.sync == nil {
		return
	}
	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
	defer cancel()

	if err := p.sync.Watched(ctx, animeID, episode); err != nil {
		p.log.Warn("record watched", "anime", animeID, "episode", episode, "err", err)
	}
	p.autoDelete(animeID)
}

func (p *Playback) autoDelete(animeID int) {
	if p.cache == nil {
		return
	}
	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
	defer cancel()
	if _, err := p.cache.AutoDelete(ctx, animeID); err != nil {
		p.log.Warn("auto-delete watched", "anime", animeID, "err", err)
	}
}

func (p *Playback) save(animeID, episode int, ev player.Event, played, ending float64) bool {
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()

	state := store.PlaybackState{
		AnimeID:  animeID,
		EpKey:    epKey(episode),
		Position: ev.Position,
		Duration: ev.Duration,
		Played:   played,
		Ending:   ending,
	}
	watched, err := p.store.SavePlayback(ctx, state)
	if err != nil {
		p.log.Warn("save playback", "err", err)
		return false
	}
	return watched && p.store.Reached(ctx, state)
}

func epKey(episode int) string { return fmt.Sprint(episode) }
