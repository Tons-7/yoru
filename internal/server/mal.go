package server

import (
	"context"
	"net/http"
	"strconv"
	"strings"
	"time"

	"yoru/internal/library"
	"yoru/internal/mal"
)

func (s *Server) malLogin(w http.ResponseWriter, r *http.Request) {
	if s.mal == nil || !s.mal.Configured() {
		send(w, http.StatusPreconditionFailed, map[string]any{
			"error":    "add your MyAnimeList client id in Settings first",
			"register": "https://myanimelist.net/apiconfig",
			"redirect": s.cfg.MALRedirectURI(),
		})
		return
	}

	verifier, state := mal.Verifier(), randomHex()
	s.rememberBack(r)
	err := s.store.SetSettings(r.Context(), map[string]string{
		"mal.verifier.token": verifier,
		"mal.state":          state,
	})
	if err != nil {
		s.fail(w, "mal auth state", err)
		return
	}

	http.Redirect(w, r, s.mal.AuthURL(verifier, state, s.cfg.MALRedirectURI()), http.StatusFound)
}

func (s *Server) malCallback(w http.ResponseWriter, r *http.Request) {
	ctx := r.Context()
	if s.mal == nil {
		http.Error(w, "myanimelist not configured", http.StatusPreconditionFailed)
		return
	}

	want, _ := s.store.Setting(ctx, "mal.state")
	if got := r.URL.Query().Get("state"); want == "" || got != want {
		s.connectFailed(w, r, "mal", connectExpired)
		return
	}

	verifier, _ := s.store.Setting(ctx, "mal.verifier.token")
	code := r.URL.Query().Get("code")
	if code == "" || verifier == "" {
		s.connectFailed(w, r, "mal", connectDeclined)
		return
	}
	if err := s.store.SetSettings(ctx, map[string]string{"mal.state": "", "mal.verifier.token": ""}); err != nil {
		s.log.Warn("clear mal login state", "err", err)
	}

	prev := s.mal.Token()
	token, err := s.mal.Exchange(ctx, code, verifier, s.cfg.MALRedirectURI())
	if err != nil {
		s.log.Error("mal token exchange", "err", err)
		s.connectFailed(w, r, "mal", malNotConnected(err))
		return
	}

	viewer, err := s.mal.Viewer(ctx)
	if err != nil {
		s.log.Error("mal viewer", "err", err)
		s.mal.SetToken(prev)
		s.store.SetSettings(ctx, map[string]string{
			"mal.token":         prev.Access,
			"mal.refresh.token": prev.Refresh,
			"mal.expires_at":    strconv.FormatInt(prev.Expires.Unix(), 10),
		})
		s.connectFailed(w, r, "mal", malNotConnected(err))
		return
	}

	if was, _ := s.store.Setting(ctx, "mal.user_name"); was != "" && !strings.EqualFold(was, viewer.Name) {
		if err := s.store.ForgetPushed(ctx, "mal"); err != nil {
			http.Error(w, err.Error(), http.StatusInternalServerError)
			return
		}
		s.log.Info("myanimelist account changed", "from", was, "to", viewer.Name)
	}
	if err := s.saveMALToken(ctx, token, viewer.Name, viewer.Picture); err != nil {
		http.Error(w, err.Error(), http.StatusInternalServerError)
		return
	}
	s.log.Info("myanimelist connected", "user", viewer.Name)

	go func() {
		if s.malSync == nil {
			return
		}
		ctx, cancel := context.WithTimeout(context.Background(), 5*time.Minute)
		defer cancel()
		rep, err := s.malSync.Pull(ctx)
		if err != nil {
			s.log.Warn("mal import", "err", err)
		}
		if rep.Applied > 0 && s.jobs != nil {
			s.jobs.Trigger("airing-refresh")
		}
	}()

	http.Redirect(w, r, s.afterConnect(ctx, "mal"), http.StatusFound)
}

func malNotConnected(err error) string {
	if mal.Unreachable(err) {
		return connectAway
	}
	return connectRefused
}

func (s *Server) saveMALToken(ctx context.Context, t mal.Token, name, picture string) error {
	values := map[string]string{
		"mal.token":                 t.Access,
		"mal.refresh.token":         t.Refresh,
		"mal.expires_at":            strconv.FormatInt(t.Expires.Unix(), 10),
		"mal.avatar":                picture,
		library.MALAuthErrorSetting: "",
	}
	if name != "" {
		values["mal.user_name"] = name
	}
	return s.store.SetSettings(ctx, values)
}

func (s *Server) malLogout(w http.ResponseWriter, r *http.Request) {
	clear := func() error {
		err := s.store.SetSettings(r.Context(), map[string]string{
			"mal.token":                 "",
			"mal.refresh.token":         "",
			"mal.expires_at":            "",
			"mal.user_name":             "",
			"mal.avatar":                "",
			"mal.state":                 "",
			"mal.verifier.token":        "",
			library.MALAuthErrorSetting: "",
		})
		if err == nil {
			err = s.store.ForgetPushed(r.Context(), "mal")
		}
		return err
	}
	var err error
	if s.mal != nil {
		err = s.mal.Forget(clear)
	} else {
		err = clear()
	}
	if err != nil {
		s.fail(w, "myanimelist logout", err)
		return
	}

	s.log.Info("myanimelist disconnected")
	send(w, http.StatusOK, map[string]any{"connected": false})
}
