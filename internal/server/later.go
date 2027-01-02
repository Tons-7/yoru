package server

import (
	"context"
	"net/http"
	"slices"
	"strconv"
	"time"

	"yoru/internal/store"
)

const farthestPlan = 366 * 24 * time.Hour

func (s *Server) downloadLater(w http.ResponseWriter, r *http.Request) {
	var body struct {
		AnimeID  int   `json:"animeId"`
		Season   int   `json:"season"`
		Episodes []int `json:"episodes"`
		StartAt  int64 `json:"startAt"`

		Chosen []store.PlannedEpisode `json:"chosen"`
	}
	if !decode(w, r, &body) {
		return
	}
	episodes := slices.DeleteFunc(body.Episodes, func(episode int) bool { return episode <= 0 })
	slices.Sort(episodes)
	episodes = slices.Compact(episodes)
	at := time.Unix(body.StartAt, 0)
	switch {
	case body.AnimeID <= 0 || len(episodes) == 0 || body.StartAt <= 0:
		send(w, http.StatusBadRequest, map[string]any{"error": "animeId, episodes and startAt are required"})
		return
	case time.Until(at) > farthestPlan:
		send(w, http.StatusBadRequest, map[string]any{"error": "pick a day within the next year"})
		return
	case s.prefetch == nil:
		send(w, http.StatusServiceUnavailable, map[string]any{"error": "torrent engine unavailable"})
		return
	}
	chosen := slices.DeleteFunc(body.Chosen, func(one store.PlannedEpisode) bool { return !releaseHash.MatchString(one.InfoHash) })
	planned, err := s.store.PlanDownloads(r.Context(), body.AnimeID, body.Season, episodes, at, chosen...)
	if err != nil {
		s.fail(w, "plan downloads", err)
		return
	}
	s.downloader.Wake()
	send(w, http.StatusOK, map[string]any{"planned": planned})
}

func (s *Server) dropLater(w http.ResponseWriter, r *http.Request) {
	animeID, _ := strconv.Atoi(r.PathValue("anime"))
	var episodes []int
	for _, text := range r.URL.Query()["episode"] {
		if episode, err := strconv.Atoi(text); err == nil && episode > 0 {
			episodes = append(episodes, episode)
		}
	}
	if animeID <= 0 || len(episodes) == 0 {
		send(w, http.StatusBadRequest, map[string]any{"error": "anime id and episodes are required"})
		return
	}
	dropped, err := s.store.DropLater(context.WithoutCancel(r.Context()), animeID, episodes)
	if err != nil {
		s.fail(w, "drop planned downloads", err)
		return
	}
	send(w, http.StatusOK, map[string]any{"dropped": dropped})
}
