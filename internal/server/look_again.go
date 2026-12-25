package server

import (
	"context"
	"errors"
	"net/http"
	"strconv"

	"yoru/internal/library"
)

func (s *Server) lookAgain(w http.ResponseWriter, r *http.Request) {
	animeID, _ := strconv.Atoi(r.URL.Query().Get("id"))
	episode, _ := strconv.Atoi(r.URL.Query().Get("episode"))
	if animeID == 0 || s.playback == nil {
		send(w, http.StatusBadRequest, map[string]any{"error": "id is required"})
		return
	}
	prefs, chosen := s.preferences(r.Context(), animeID), false
	switch a := r.URL.Query().Get("audio"); a {
	case "sub", "dub", "either":
		prefs.Audio, chosen = a, true
	}
	err := s.playback.LookAgain(r.Context(), library.PlayRequest{
		AnimeID: animeID, Episode: episode, AudioChosen: chosen, Prefs: prefs,
	})
	if err == nil {
		send(w, http.StatusOK, map[string]any{"ready": true})
		return
	}
	var missing *library.NoRelease
	if !errors.As(err, &missing) {
		s.fail(w, "look for the episode again", err)
		return
	}
	out := map[string]any{"error": missing.Error(), "unaired": missing.Unaired}
	s.describeMissing(r.Context(), animeID, episode, missing, out)
	send(w, http.StatusOK, out)
}

func (s *Server) describeMissing(ctx context.Context, animeID, episode int, missing *library.NoRelease, out map[string]any) {
	if missing.RawTitle != "" {
		out["rawAvailable"] = true
		out["rawTitle"] = missing.RawTitle
	}
	if missing.Unaired || missing.RawOnly && !missing.OldRaw ||
		(missing.Found == 0 || missing.RawOnly) && s.store.LatestAired(ctx, animeID) == episode {
		out["notOut"] = true
	}
	if missing.Unaired {
		out["unaired"] = true
	}
}
