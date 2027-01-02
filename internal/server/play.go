package server

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"regexp"
	"strconv"
	"strings"

	"yoru/internal/disk"
	"yoru/internal/library"
	"yoru/internal/torrent"
)

type playBody struct {
	AnimeID  int    `json:"animeId"`
	Episode  int    `json:"episode"`
	Season   int    `json:"season"`
	InfoHash string `json:"infoHash"`
	External bool   `json:"external"`
	AllowRaw bool   `json:"allowRaw"`
	Keep     bool   `json:"keep"`
	Audio    string `json:"audio,omitempty"`
	Arrival  string `json:"arrival,omitempty"`
	Ticket   string `json:"ticket,omitempty"`
}

var releaseHash = regexp.MustCompile(`^[0-9a-fA-F]{40}$`)

func (s *Server) play(w http.ResponseWriter, r *http.Request) {
	if s.playback == nil {
		send(w, http.StatusServiceUnavailable, map[string]any{
			"error": "torrent engine unavailable",
		})
		return
	}

	var body playBody
	if !decode(w, r, &body) {
		return
	}
	if body.AnimeID == 0 {
		send(w, http.StatusBadRequest, map[string]any{"error": "animeId is required"})
		return
	}
	if body.InfoHash != "" && !releaseHash.MatchString(body.InfoHash) {
		send(w, http.StatusBadRequest, map[string]any{"error": "That release can't be read. Choose another one."})
		return
	}
	ctx, done := s.starts.start(r.Context(), body.Ticket)
	defer done()
	r = r.WithContext(ctx)
	prefs := s.preferences(r.Context(), body.AnimeID)
	chosen := false
	switch body.Audio {
	case "sub", "dub", "either":
		prefs.Audio, chosen = body.Audio, true
	}

	if !chosen && body.InfoHash == "" {
		chosen = s.playback.SavedAudio(r.Context(), body.AnimeID, body.Episode)
	}
	if body.Arrival != "" && !body.External && fromHost(r) {
		s.playback.GiveWayToBrowser(r.Context())
	}
	session, err := s.playback.Start(r.Context(), library.PlayRequest{
		AnimeID:     body.AnimeID,
		Episode:     body.Episode,
		Season:      body.Season,
		InfoHash:    body.InfoHash,
		External:    body.External && fromHost(r),
		AllowRaw:    body.AllowRaw,
		Keep:        body.Keep,
		Arrival:     body.Arrival,
		AudioChosen: chosen,
		Prefs:       prefs,
	})
	if err != nil {
		if errors.Is(err, context.Canceled) && r.Context().Err() != nil {
			s.log.Debug("play left", "anime", body.AnimeID, "episode", body.Episode)
		} else {
			s.log.Error("play", "anime", body.AnimeID, "episode", body.Episode, "err", err)
		}

		out := map[string]any{"error": engineWords(err)}
		var missing *library.NoRelease
		if errors.As(err, &missing) {
			s.describeMissing(r.Context(), body.AnimeID, body.Episode, missing, out)
		}
		if code := playCode(err); code != "" {
			out["code"] = code
		}
		send(w, http.StatusBadGateway, out)
		return
	}
	send(w, http.StatusOK, session)
}

func (s *Server) playAutomatic(w http.ResponseWriter, r *http.Request) {
	var body playBody
	if !decode(w, r, &body) {
		return
	}
	if body.AnimeID == 0 || body.Episode <= 0 {
		send(w, http.StatusBadRequest, map[string]any{"error": "animeId and episode are required"})
		return
	}
	if s.playback != nil {
		if err := s.playback.Automatic(r.Context(), body.AnimeID, body.Episode); err != nil {
			s.fail(w, "back to automatic", err)
			return
		}
	}
	send(w, http.StatusOK, map[string]any{"ok": true})
}

func playCode(err error) string {
	var player *library.PlayerFailed
	switch {
	case errors.Is(err, library.ErrNoIndexers):
		return "no-sites"
	case errors.As(err, &player):
		return "player-failed"
	}
	return ""
}

func engineWords(err error) string {
	text := err.Error()
	if mark := torrent.ErrUnavailable.Error() + ": "; errors.Is(err, torrent.ErrUnavailable) {
		if i := strings.LastIndex(text, mark); i >= 0 {
			return text[i+len(mark):]
		}
	}
	return text
}

func (s *Server) playStage(w http.ResponseWriter, r *http.Request) {
	animeID, _ := strconv.Atoi(r.URL.Query().Get("id"))
	episode, _ := strconv.Atoi(r.URL.Query().Get("episode"))
	stage, _ := s.playback.Stage(animeID, episode)
	send(w, http.StatusOK, stage)
}

func (s *Server) cacheStatus(w http.ResponseWriter, r *http.Request) {
	usage, err := s.store.CacheUsage(r.Context())
	if err != nil {
		s.fail(w, "cache usage", err)
		return
	}
	if free, total, drive, err := disk.Space(s.cfg.CacheDir); err == nil {
		usage.FreeBytes, usage.Drive = &free, drive
		if total > 0 {
			usage.TotalBytes = &total
		}
	}
	usage.Away = s.cache != nil && s.cache.Away()
	send(w, http.StatusOK, usage)
}

func (s *Server) watchedToGo(w http.ResponseWriter, r *http.Request) {
	if s.cache == nil {
		send(w, http.StatusOK, map[string]any{"episodes": 0, "bytes": 0})
		return
	}
	going, err := s.cache.WatchedToGo(r.Context(), r.URL.Query().Get("mode"))
	if err != nil {
		s.fail(w, "watched episodes", err)
		return
	}
	var bytes int64
	for _, e := range going {
		bytes += e.Bytes
	}
	send(w, http.StatusOK, map[string]any{"episodes": len(going), "bytes": bytes})
}

func (s *Server) keepWatched(w http.ResponseWriter, r *http.Request) {
	var body struct {
		Mode string `json:"mode"`
	}
	if !decode(w, r, &body) {
		return
	}
	if s.cache == nil {
		send(w, http.StatusOK, map[string]any{"kept": 0})
		return
	}
	kept, keptStay, err := s.cache.KeepWatched(r.Context(), body.Mode)
	if err != nil {
		s.fail(w, "keep watched episodes", err)
		return
	}
	send(w, http.StatusOK, map[string]any{"kept": kept, "keptStay": keptStay})
}

func (s *Server) stopPlayback(w http.ResponseWriter, r *http.Request) {
	if s.playback != nil {
		s.playback.StopPlayers()
	} else if s.player != nil {
		s.player.Stop()
	}

	var body struct {
		AnimeID int `json:"animeId"`
		Episode int `json:"episode"`
	}
	json.NewDecoder(http.MaxBytesReader(w, r.Body, 1<<16)).Decode(&body)
	if s.playback != nil {
		if animeID, episode, _ := s.playback.External(); animeID != 0 {
			body.AnimeID, body.Episode = animeID, episode
		}
	}
	if body.AnimeID != 0 && s.playback != nil {
		s.playback.Suspend(r.Context(), body.AnimeID, body.Episode)
	}
	send(w, http.StatusOK, map[string]any{"stopped": true})
}

func (s *Server) externalPlayer(w http.ResponseWriter, r *http.Request) {
	if s.playback == nil {
		send(w, http.StatusOK, map[string]any{})
		return
	}
	animeID, episode, failed := s.playback.External()
	out := map[string]any{"animeId": animeID, "episode": episode}
	if animeID != 0 {
		out["title"] = s.store.ShownTitle(r.Context(), animeID)
	}
	if failed != "" {
		out["failed"] = failed
	}
	next := s.playback.ExternalNext()
	running, asking := s.playback.ExternalOpen()
	out["running"], out["next"], out["shown"] = running, next, s.playback.ExternalShown()
	if asking != nil {
		out["stillWatching"] = asking
	}
	send(w, http.StatusOK, out)
}
