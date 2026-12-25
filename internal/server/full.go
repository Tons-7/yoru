package server

import (
	"context"
	"net/http"
	"strconv"

	"yoru/internal/disk"
	"yoru/internal/library"
)

var cacheSpace = disk.Space

func (s *Server) cacheFull(w http.ResponseWriter, r *http.Request) {
	id, _ := strconv.Atoi(r.URL.Query().Get("id"))
	if s.cache == nil {
		send(w, http.StatusOK, map[string]any{"full": false})
		return
	}
	out := map[string]any{"full": s.prefetch.NoRoomFor(r.Context(), id)}
	free, total, drive, err := cacheSpace(s.cfg.CacheDir)
	low := err == nil && total > 0 && free < library.MinFree
	if low {
		out["freeBytes"], out["drive"] = free, drive
	}
	if !low && out["full"] == false {
		send(w, http.StatusOK, out)
		return
	}
	watched, err := s.cache.WatchedOf(r.Context(), id)
	if err != nil {
		s.fail(w, "watched episodes", err)
		return
	}
	var bytes int64
	for _, e := range watched {
		bytes += e.Bytes
	}
	out["watched"], out["bytes"] = len(watched), bytes
	send(w, http.StatusOK, out)
}

func (s *Server) cacheOver(w http.ResponseWriter, r *http.Request) {
	budget, err := strconv.ParseInt(r.URL.Query().Get("budget"), 10, 64)
	if err != nil {
		send(w, http.StatusBadRequest, map[string]any{"error": "budget is required"})
		return
	}
	if s.cache == nil {
		send(w, http.StatusOK, map[string]any{"episodes": 0, "bytes": 0})
		return
	}
	episodes, bytes, err := s.cache.OverBudget(r.Context(), budget)
	if err != nil {
		s.fail(w, "episodes over the budget", err)
		return
	}
	send(w, http.StatusOK, map[string]any{"episodes": episodes, "bytes": bytes})
}

func (s *Server) cacheMakeRoom(w http.ResponseWriter, r *http.Request) {
	var body struct {
		AnimeID int `json:"animeId"`
	}
	if !decode(w, r, &body) {
		return
	}
	if s.cache == nil {
		send(w, http.StatusServiceUnavailable, map[string]any{"error": "torrent engine unavailable"})
		return
	}
	removed, err := s.cache.RemoveWatched(context.WithoutCancel(r.Context()), body.AnimeID)
	if err != nil {
		s.removeFailed(w, "remove watched episodes", err)
		return
	}
	if removed > 0 {
		s.prefetch.TryAgain(body.AnimeID)
	}
	send(w, http.StatusOK, map[string]any{"removed": removed})
}
