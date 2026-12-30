package server

import (
	"context"
	"maps"
	"slices"
	"strconv"
	"time"

	"yoru/internal/player"
	"yoru/internal/skipfind"
	"yoru/internal/transcode"
)

var neighbours = []int{-1, 1, -2, 2, -3, 3}

func (s *Server) comparable(ctx context.Context, animeID, episode int, parts []string) (out []string) {
	beside := slices.ContainsFunc(neighbours, func(d int) bool {
		if episode+d < 1 {
			return false
		}
		_, ok := s.episodeOnDisk(ctx, animeID, episode+d)
		return ok
	})
	for _, part := range parts {
		if _, kept := s.store.SkipPrint(ctx, animeID, part); kept || beside {
			out = append(out, part)
		}
	}
	return out
}

func (s *Server) findSkipsLater(animeID, episode int, parts []string) bool {
	if s.streams == nil || len(parts) == 0 || !s.canFind() {
		return false
	}
	s.findMu.Lock()
	at, tried := s.findTried[sessionID(animeID, episode)]
	s.findMu.Unlock()
	if tried && time.Since(at) < time.Hour {
		return false
	}
	_, whole := s.episodeOnDisk(context.Background(), animeID, episode)
	return (!whole || s.streams.Converting()) && len(s.comparable(context.Background(), animeID, episode, parts)) > 0
}

func (s *Server) findSkipsSoon(animeID, episode int, parts []string) bool {
	if s.streams == nil || len(parts) == 0 || s.streams.Converting() || !s.canFind() {
		return false
	}
	if _, ok := s.episodeOnDisk(context.Background(), animeID, episode); !ok {
		return false
	}
	if parts = s.comparable(context.Background(), animeID, episode, parts); len(parts) == 0 {
		return false
	}
	key := sessionID(animeID, episode)
	s.findMu.Lock()
	defer s.findMu.Unlock()
	if s.finding[animeID] {
		return true
	}
	if at, ok := s.findTried[key]; ok && time.Since(at) < time.Hour {
		return false
	}
	maps.DeleteFunc(s.findTried, func(_ string, at time.Time) bool { return time.Since(at) >= time.Hour })
	s.findTried[key] = time.Now()
	s.finding[animeID] = true
	go func() {
		defer func() {
			s.findMu.Lock()
			delete(s.finding, animeID)
			s.findMu.Unlock()
		}()
		ctx, cancel := detached(5 * time.Minute)
		defer cancel()
		s.findSkips(ctx, animeID, episode, parts)
	}()
	return true
}

func (s *Server) findSkips(ctx context.Context, animeID, episode int, parts []string) {
	path, ok := s.episodeOnDisk(ctx, animeID, episode)
	if !ok {
		return
	}
	ffmpeg := s.cfg.Tool("ffmpeg")
	prober := transcode.NewProber(s.cfg.Tool("ffprobe"))
	probed := map[string]*transcode.MediaInfo{}
	window := func(path, part string) (start float64, items []uint32, err error) {
		info, ok := probed[path]
		if !ok {
			if info, err = prober.Probe(ctx, path); err != nil {
				return 0, nil, err
			}
			probed[path] = info
		}
		start, length := skipfind.Window(part, info.Duration)
		items, err = skipfind.Fingerprint(ctx, ffmpeg, path, start, length)
		return start, items, err
	}
	at := func(path string, start float64, from, to int) (float64, float64) {
		end := start + float64(to-1)*skipfind.Point + skipfind.Heard/2
		return start + float64(from)*skipfind.Point, min(end, probed[path].Duration)
	}
	save := func(ep int, path, part string, from, to float64) {
		if s.store.FoundRejected(ctx, animeID, ep, part) {
			return
		}
		r := player.SkipRange{Kind: part, Start: from, End: to, Source: "found", Length: probed[path].Duration}
		s.snapEdges(ctx, path, probed[path].Chapters, &r)
		if err := s.store.SaveOwnSkip(ctx, animeID, ep, r); err != nil {
			s.log.Warn("save found skip", "anime", animeID, "episode", ep, "err", err)
		}
	}

	for _, part := range parts {
		start, items, err := window(path, part)
		if err != nil {
			s.log.Debug("fingerprint episode", "anime", animeID, "episode", episode, "err", err)
			return
		}
		if kept, ok := s.store.SkipPrint(ctx, animeID, part); ok {
			if m, ok := skipfind.Covers(kept, items); ok {
				from, to := at(path, start, m.BStart, m.BEnd)
				save(episode, path, part, from, to)
				s.log.Info("skip found from the show's print", "anime", animeID, "episode", episode, "part", part)
				continue
			}
		}
		for _, d := range neighbours {
			if episode+d < 1 {
				continue
			}
			other, ok := s.episodeOnDisk(ctx, animeID, episode+d)
			if !ok {
				continue
			}
			oStart, oItems, err := window(other, part)
			if err != nil {
				continue
			}
			m, ok := skipfind.Shared(items, oItems)
			if !ok {
				continue
			}
			from, to := at(path, start, m.AStart, m.AEnd)
			save(episode, path, part, from, to)
			from, to = at(other, oStart, m.BStart, m.BEnd)
			save(episode+d, other, part, from, to)
			if err := s.store.SaveSkipPrint(ctx, animeID, part, items[m.AStart:m.AEnd]); err != nil {
				s.log.Warn("keep skip print", "anime", animeID, "err", err)
			}
			s.log.Info("skip found in shared sound", "anime", animeID, "episode", episode, "with", episode+d, "part", part)
			break
		}
	}
}

func (s *Server) playedOnDisk(ctx context.Context, animeID, episode int) (path string, playing bool) {
	return s.releaseOnDisk(ctx, animeID, episode, 0)
}

func (s *Server) releaseOnDisk(ctx context.Context, animeID, episode int, length float64) (path string, playing bool) {
	if s.streams == nil {
		return "", false
	}
	session, playing := s.streams.EpisodeOf(sessionID(animeID, episode), length)
	if !playing {
		return "", false
	}
	return s.wholePath(ctx, session, animeID, episode), true
}

func (s *Server) wholePath(ctx context.Context, session *transcode.Session, animeID, episode int) string {
	if !isTorrentSource(session.Source) {
		return session.Source
	}
	rec, found, err := s.torrentBehind(ctx, animeID, episode, session.Source)
	if err != nil || !found || !s.torrentWhole(ctx, rec) {
		return ""
	}
	return s.cachePath(rec)
}

func (s *Server) episodeOnDisk(ctx context.Context, animeID, episode int) (string, bool) {
	if path, _ := s.playedOnDisk(ctx, animeID, episode); path != "" {
		return path, true
	}
	if f, err := s.store.LocalEpisode(ctx, animeID, episode); err == nil && f.Path != "" {
		return f.Path, true
	}
	rec, ok, err := s.store.TorrentForEpisode(ctx, animeID, strconv.Itoa(episode))
	if err != nil || !ok {
		return "", false
	}
	if !s.torrentWhole(ctx, rec) {
		return "", false
	}
	path := s.cachePath(rec)
	return path, path != ""
}
