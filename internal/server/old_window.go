package server

import (
	"net/http"
	"slices"
	"strings"

	"yoru/internal/config"
	"yoru/internal/oldwindow"
)

var carriedFromWindow = []string{
	"yoru.anime4k", "yoru.downloads.sort", "yoru.home.folded", "yoru.home.order", "yoru.keys", "yoru.library.layout",
	"yoru.library.view", "yoru.mini.corner", "yoru.notify.desktop", "yoru.player", "yoru.schedule.layout",
	"yoru.schedule.view", "yoru.search.recent", "yoru.smooth", "yoru.together.name", "yoru.together.overlay",
	"yoru.whatsnew.seen",
}

func (s *Server) oldWindow(w http.ResponseWriter, r *http.Request) {
	values, err := oldwindow.Read(config.WindowFolder(s.cfg.ProfileDir()), "yoru.")
	if err != nil {
		s.log.Warn("read what the old window kept", "err", err)
	}
	for key := range values {
		if !strings.HasPrefix(key, "yoru.episodes.") && !slices.Contains(carriedFromWindow, key) {
			delete(values, key)
		}
	}
	send(w, http.StatusOK, map[string]any{"values": values, "problem": err != nil})
}
