package server

import "net/http"

func (s *Server) japaneseFont(w http.ResponseWriter, r *http.Request) {
	if s.deps == nil {
		http.NotFound(w, r)
		return
	}
	path, err := s.deps.JapaneseFont(r.Context())
	if err != nil {
		if r.Context().Err() == nil {
			s.log.Warn("the Japanese font could not be fetched", "err", err)
		}
		send(w, http.StatusBadGateway, map[string]any{"error": "Couldn't get the Japanese font"})
		return
	}
	w.Header().Set("Content-Type", "font/otf")
	w.Header().Set("Cache-Control", "private, max-age=31536000, immutable")
	http.ServeFile(w, r, path)
}
