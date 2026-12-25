package server

import (
	"net/http"
	"strconv"

	"yoru/internal/anilist"
	"yoru/internal/library"
)

func (s *Server) savedCard(w http.ResponseWriter, r *http.Request) {
	id, _ := strconv.Atoi(r.PathValue("id"))
	if id == 0 {
		send(w, http.StatusBadRequest, map[string]any{"error": "id is required"})
		return
	}
	record, _, ok, err := s.store.AnimeRecord(r.Context(), id)
	if err != nil {
		s.fail(w, "saved card", err)
		return
	}
	if !ok {
		send(w, http.StatusNotFound, map[string]any{"error": "nothing is saved for this show"})
		return
	}
	send(w, http.StatusOK, s.decorateOnly(r, []anilist.Media{library.FromRecord(record)})[0])
}
