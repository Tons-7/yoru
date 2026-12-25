package server

import (
	"context"
	"errors"
	"math"
	"net/http"
	"os/exec"
	"slices"
	"strings"
	"sync"
	"time"

	"yoru/internal/player"
	"yoru/internal/proc"
	"yoru/internal/skipfind"
	"yoru/internal/transcode"
)

func (s *Server) markSkip(w http.ResponseWriter, r *http.Request) {
	var body struct {
		AnimeID  int     `json:"animeId"`
		Episode  int     `json:"episode"`
		Kind     string  `json:"kind"`
		Start    float64 `json:"start"`
		End      float64 `json:"end"`
		Duration float64 `json:"duration"`
	}
	if !decode(w, r, &body) {
		return
	}
	if body.AnimeID == 0 || body.Episode <= 0 || body.Kind != "op" && body.Kind != "ed" {
		send(w, http.StatusBadRequest, map[string]any{"error": "a show, an episode and op or ed are required"})
		return
	}
	if !skipSpan(body.Start, body.End) {
		send(w, http.StatusBadRequest, map[string]any{"error": "an opening or ending runs 5 seconds to 5 minutes"})
		return
	}
	mark := player.SkipRange{Kind: body.Kind, Start: body.Start, End: body.End, Source: "marked", Length: body.Duration}
	snapped := s.snapMark(r.Context(), body.AnimeID, body.Episode, &mark)
	if err := s.store.SaveOwnSkip(r.Context(), body.AnimeID, body.Episode, mark); err != nil {
		s.fail(w, "mark skip", err)
		return
	}
	s.findMu.Lock()
	s.markedAt[sessionID(body.AnimeID, body.Episode)] = time.Now()
	s.findMu.Unlock()
	time.AfterFunc(markSettles, func() { s.shareMarks(body.AnimeID, body.Episode) })
	go s.afterMark(body.AnimeID, body.Episode, mark)
	send(w, http.StatusOK, map[string]any{"ok": true, "start": mark.Start, "end": mark.End, "snapped": snapped})
}

func (s *Server) snapMark(ctx context.Context, animeID, episode int, mark *player.SkipRange) string {
	ctx, cancel := context.WithTimeout(ctx, 4*time.Second)
	defer cancel()
	path, live := s.releaseOnDisk(ctx, animeID, episode, mark.Length)
	var chapters []transcode.Chapter
	if live {
		if session, found := s.streams.EpisodeOf(sessionID(animeID, episode), mark.Length); found {
			if path == "" {
				path = session.Source
			}
			if session.Info != nil {
				chapters = session.Info.Chapters
			}
		}
	} else if onDisk, ok := s.episodeOnDisk(ctx, animeID, episode); ok {
		path = onDisk
		if info, err := transcode.NewProber(s.cfg.Tool("ffprobe")).Probe(ctx, path); err == nil {
			chapters = info.Chapters
		}
	}
	return s.snapEdges(ctx, path, chapters, mark)
}

func (s *Server) snapEdges(ctx context.Context, path string, chapters []transcode.Chapter, r *player.SkipRange) string {
	ctx, cancel := context.WithTimeout(ctx, 10*time.Second)
	defer cancel()
	ffmpeg := s.cfg.Tool("ffmpeg")
	raw := *r
	edges := [2]*float64{&r.Start, &r.End}
	var moved [2]string
	var wg sync.WaitGroup
	for i, at := range edges {
		if t, near := nearChapter(chapters, *at); near {
			*at, moved[i] = t, "chapters"
			continue
		}
		if path == "" {
			continue
		}
		wg.Go(func() {
			from, length := skipfind.SnapWindow(*at)
			quiet, err := skipfind.Silences(ctx, ffmpeg, path, from, length)
			if err != nil {
				s.log.Debug("snap skip edge", "err", err)
				return
			}
			if t, found := skipfind.Snap(quiet, *at, i == 0, from, from+length); found {
				*at, moved[i] = t, "sound"
			}
		})
	}
	wg.Wait()
	if !skipSpan(r.Start, r.End) {
		r.Start, r.End = raw.Start, raw.End
		return ""
	}
	if moved[0] == "chapters" || moved[1] == "chapters" {
		return "chapters"
	}
	return max(moved[0], moved[1])
}

func nearChapter(chapters []transcode.Chapter, at float64) (float64, bool) {
	best, found := at, false
	for _, c := range chapters {
		if t := c.Start; t > 0 && math.Abs(t-at) <= skipfind.SnapReach && (!found || math.Abs(t-at) < math.Abs(best-at)) {
			best, found = t, true
		}
	}
	return best, found
}

func skipSpan(start, end float64) bool {
	span := end - start
	return start >= 0 && span >= 5 && span <= 300
}

var markSettles = 5 * time.Minute

func (s *Server) shareMarks(animeID, episode int) {
	if s.enricher == nil {
		return
	}
	key := sessionID(animeID, episode)
	s.findMu.Lock()
	at, held := s.markedAt[key]
	settled := !held || time.Since(at) >= markSettles
	if settled {
		delete(s.markedAt, key)
	}
	s.findMu.Unlock()
	if !settled {
		return
	}
	ctx, cancel := detached(30 * time.Second)
	defer cancel()
	own, err := s.store.OwnSkips(ctx, animeID, episode)
	if err != nil {
		s.log.Debug("read marked skips", "anime", animeID, "err", err)
	}
	for _, r := range own {
		if r.Source == "marked" {
			s.shareSkip(animeID, episode, r, r.Length)
		}
	}
}

func (s *Server) afterMark(animeID, episode int, mark player.SkipRange) {
	ctx, cancel := detached(2 * time.Minute)
	defer cancel()
	if !skipfind.Usable(mark.End - mark.Start) {
		return
	}
	path, playing := s.releaseOnDisk(ctx, animeID, episode, mark.Length)
	if !playing {
		path, _ = s.episodeOnDisk(ctx, animeID, episode)
	}
	if path == "" || !s.canFind() {
		return
	}
	items, err := skipfind.Fingerprint(ctx, s.cfg.Tool("ffmpeg"), path, mark.Start, mark.End-mark.Start)
	if err == nil && len(items) > 0 {
		err = s.store.SaveSkipPrint(ctx, animeID, mark.Kind, items)
	}
	if err != nil {
		s.log.Debug("keep marked skip's print", "anime", animeID, "err", err)
	}
}

func (s *Server) forgetSkipMarks(w http.ResponseWriter, r *http.Request) {
	var body struct {
		AnimeID int `json:"animeId"`
		Episode int `json:"episode"`
	}
	if !decode(w, r, &body) {
		return
	}
	if err := s.store.ForgetMarks(r.Context(), body.AnimeID, body.Episode); err != nil {
		s.fail(w, "forget skip marks", err)
		return
	}
	s.findMu.Lock()
	delete(s.findTried, sessionID(body.AnimeID, body.Episode))
	s.findMu.Unlock()
	send(w, http.StatusOK, map[string]any{"ok": true})
}

func (s *Server) voteSkip(w http.ResponseWriter, r *http.Request) {
	var body struct {
		ID      string `json:"id"`
		Up      bool   `json:"up"`
		AnimeID int    `json:"animeId"`
		Episode int    `json:"episode"`
		Kind    string `json:"kind"`
	}
	if !decode(w, r, &body) {
		return
	}
	var err error
	switch {
	case body.Up:
	case body.ID != "":
		err = s.store.RejectSkip(r.Context(), body.ID)
	case body.Kind == "op" || body.Kind == "ed":
		err = s.store.RejectFound(r.Context(), body.AnimeID, body.Episode, body.Kind)
	}
	if err != nil {
		s.fail(w, "wrong skip", err)
		return
	}
	if s.enricher != nil && body.ID != "" {
		go func() {
			ctx, cancel := detached(time.Minute)
			defer cancel()
			if err := s.enricher.VoteSkip(ctx, body.ID, body.Up); err != nil {
				s.log.Debug("vote on skip", "id", body.ID, "err", err)
			}
		}()
	}
	w.WriteHeader(http.StatusNoContent)
}

func (s *Server) skipFinder(w http.ResponseWriter, _ *http.Request) {
	_, err := exec.LookPath(s.cfg.Tool("ffmpeg"))
	send(w, http.StatusOK, map[string]any{"available": s.canFind(), "missing": err != nil})
}

type toolCheck struct {
	sync.Mutex
	tool string
	ok   bool
	at   time.Time
}

var finderCheck, drawCheck toolCheck

func (s *Server) canFind() bool {
	return finderCheck.has(s.cfg.Tool("ffmpeg"), "-muxers", "chromaprint")
}

func (s *Server) canDrawSubtitles() bool {
	return drawCheck.has(s.cfg.Tool("ffmpeg"), "-filters", "subtitles")
}

func (c *toolCheck) has(tool, list, name string) bool {
	c.Lock()
	stale := c.tool != tool || !c.ok && time.Since(c.at) > 10*time.Minute
	known := c.ok
	if stale {
		c.at = time.Now()
	}
	c.Unlock()
	if !stale {
		return known
	}
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	out, err := proc.Hide(exec.CommandContext(ctx, tool, "-hide_banner", list)).Output()
	ok := err == nil && slices.Contains(strings.Fields(string(out)), name)
	at := time.Now()
	if _, ran := errors.AsType[*exec.ExitError](err); err != nil && !ran {
		at = time.Time{}
	}
	c.Lock()
	c.tool, c.at, c.ok = tool, at, ok
	c.Unlock()
	return ok
}
