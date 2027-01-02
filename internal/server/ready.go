package server

import (
	"context"
	"maps"
	"time"

	"yoru/internal/library"
)

const (
	readyLead  = 3 * time.Minute
	readyRetry = 30 * time.Second
)

func (s *Server) maybeReadyNext(ctx context.Context, animeID, episode int, position, duration float64) {
	s.readyNext(ctx, animeID, episode, position, duration, func() bool {
		if s.streams == nil {
			return false
		}
		current, ok := s.streams.EpisodeOf(sessionID(animeID, episode), duration)
		return ok && s.sourceComplete(ctx, current)
	})
}

func (s *Server) readyNext(ctx context.Context, animeID, episode int, position, duration float64, whole func() bool) {
	if s.playback == nil || duration <= 0 || duration-position > readyLead.Seconds() || !whole() {
		return
	}
	key := sessionID(animeID, episode)
	s.readyMu.Lock()
	if at, tried := s.readying[key]; tried && time.Since(at) < time.Hour {
		s.readyMu.Unlock()
		return
	}
	maps.DeleteFunc(s.readying, func(_ string, at time.Time) bool { return time.Since(at) >= time.Hour })
	s.readying[key] = time.Now()
	s.readyMu.Unlock()

	go func() {
		ctx, cancel := detached(3 * time.Minute)
		defer cancel()
		began := time.Now()
		next, err := s.playback.ReadyNext(ctx, animeID, episode)
		if err != nil {
			s.log.Debug("next episode not readied", "anime", animeID, "episode", episode, "err", err)
			s.readyLater(key, err)
			return
		}
		s.log.Info("next episode readied", "anime", next.AnimeID, "episode", next.Episode,
			"took", time.Since(began).Round(time.Millisecond))
	}()
}

func (s *Server) readyLater(key string, err error) {
	if library.NotReadied(err) {
		return
	}
	s.readyMu.Lock()
	s.readying[key] = time.Now().Add(readyRetry - time.Hour)
	s.readyMu.Unlock()
}
