package server

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"errors"
	"net/http"
	"strconv"
	"time"

	"yoru/internal/anilist"
	"yoru/internal/library"
	"yoru/internal/store"
)

func (s *Server) anilistCreds(ctx context.Context) (id, secret string) {
	id, _ = s.store.Setting(ctx, "anilist.client_id")
	if id == "" {
		return s.cfg.AniList.ClientID, s.cfg.AniList.ClientSecret
	}
	secret, _ = s.store.Setting(ctx, "anilist.client_secret")
	return id, secret
}

func (s *Server) authLogin(w http.ResponseWriter, r *http.Request) {
	clientID, _ := s.anilistCreds(r.Context())
	if clientID == "" {
		send(w, http.StatusPreconditionFailed, map[string]any{
			"error":    "add your AniList client id and secret in Settings first",
			"register": "https://anilist.co/settings/developer",
			"redirect": s.cfg.RedirectURI(),
		})
		return
	}

	state := randomHex()
	s.rememberBack(r)
	if err := s.store.SetSetting(r.Context(), "anilist.state", state); err != nil {
		s.fail(w, "auth state", err)
		return
	}
	http.Redirect(w, r, s.anilist.AuthorizeURL(clientID, s.cfg.RedirectURI(), state), http.StatusFound)
}

func (s *Server) authCallback(w http.ResponseWriter, r *http.Request) {
	ctx := r.Context()

	want, _ := s.store.Setting(ctx, "anilist.state")
	if got := r.URL.Query().Get("state"); want == "" || got != want {
		s.connectFailed(w, r, "anilist", connectExpired)
		return
	}
	s.store.SetSetting(ctx, "anilist.state", "")

	code := r.URL.Query().Get("code")
	if code == "" {
		s.connectFailed(w, r, "anilist", connectDeclined)
		return
	}

	clientID, clientSecret := s.anilistCreds(ctx)
	token, err := s.anilist.Exchange(ctx, clientID, clientSecret, s.cfg.RedirectURI(), code)
	if err != nil {
		s.log.Error("token exchange", "err", err)
		s.connectFailed(w, r, "anilist", connectRefused)
		return
	}
	if _, err := s.connectAniList(ctx, token); err != nil {
		s.log.Error("anilist connect", "err", err)
		s.connectFailed(w, r, "anilist", connectRefused)
		return
	}
	http.Redirect(w, r, s.afterConnect(ctx, "anilist"), http.StatusFound)
}

const (
	connectDeclined = "declined"
	connectExpired  = "expired"
	connectRefused  = "refused"
)

func (s *Server) connectFailed(w http.ResponseWriter, r *http.Request, provider, why string) {
	s.log.Warn("sign-in failed", "provider", provider, "why", why)
	back := "/settings?tab=Accounts"
	if from, _ := s.store.Setting(r.Context(), "auth.back"); from == "setup" {
		back = "/setup?step=account"
	}
	s.store.SetSetting(r.Context(), "auth.back", "")
	http.Redirect(w, r, back+"&failed="+provider+"&why="+why, http.StatusFound)
}

func (s *Server) rememberBack(r *http.Request) {
	back := ""
	if r.URL.Query().Get("from") == "setup" {
		back = "setup"
	}
	s.store.SetSetting(r.Context(), "auth.back", back)
}

func (s *Server) afterConnect(ctx context.Context, provider string) string {
	back, _ := s.store.Setting(ctx, "auth.back")
	s.store.SetSetting(ctx, "auth.back", "")
	if back == "setup" {
		return "/setup?step=account"
	}
	return "/settings?connected=" + provider
}

func (s *Server) authToken(w http.ResponseWriter, r *http.Request) {
	var body struct {
		Token string `json:"token"`
	}
	if !decode(w, r, &body) {
		return
	}
	token, ok := anilist.PastedToken(body.Token)
	if !ok {
		send(w, http.StatusBadRequest, map[string]any{"error": "That isn't a token. Copy the whole code AniList shows."})
		return
	}
	viewer, err := s.connectAniList(r.Context(), token)
	if err != nil {
		s.log.Warn("anilist token", "err", err)
		if refused, ok := errors.AsType[anilist.Errors](err); !ok || !refused.Unauthorized() {
			send(w, http.StatusBadGateway, map[string]any{"error": "AniList isn't answering right now. Try the same code again in a minute."})
			return
		}
		send(w, http.StatusBadRequest, map[string]any{"error": "AniList didn't accept that code. Ask for a new one and paste it again."})
		return
	}
	send(w, http.StatusOK, map[string]any{"connected": true, "user": viewer.Name})
}

func (s *Server) connectAniList(ctx context.Context, token anilist.Token) (anilist.Viewer, error) {
	viewer, err := s.anilist.ViewerWith(ctx, token.AccessToken)
	if err != nil {
		return viewer, err
	}
	last := s.lastAniListUser(ctx)
	if last != "" && last != strconv.Itoa(viewer.ID) {
		if err := s.store.KeepFavourites(ctx); err != nil {
			return viewer, err
		}
		if err := s.store.ForgetPushed(ctx, store.AniListTracker); err != nil {
			return viewer, err
		}
	}
	err = s.store.SetSettings(ctx, map[string]string{
		"anilist.last_user":      strconv.Itoa(viewer.ID),
		"anilist.token":          token.AccessToken,
		"anilist.expires_at":     strconv.FormatInt(token.ExpiresAt().Unix(), 10),
		"anilist.user_id":        strconv.Itoa(viewer.ID),
		"anilist.user_name":      viewer.Name,
		"anilist.avatar":         viewer.Avatar.Medium,
		"anilist.score_fmt":      viewer.MediaListOptions.ScoreFormat,
		library.AuthErrorSetting: "",
	})
	if err != nil {
		return viewer, err
	}
	s.anilist.SetToken(token.AccessToken)
	s.log.Info("anilist connected", "user", viewer.Name, "id", viewer.ID)

	if s.importer != nil {
		go func() {
			ctx, cancel := context.WithTimeout(anilist.Background(context.Background()), 5*time.Minute)
			defer cancel()
			if _, err := s.importer.Run(ctx, viewer.ID, store.ImportMerge); err != nil {
				s.log.Warn("anilist import", "err", err)
			}
		}()
	}
	return viewer, nil
}

func (s *Server) lastAniListUser(ctx context.Context) string {
	if id, _ := s.store.Setting(ctx, "anilist.user_id"); id != "" {
		return id
	}
	id, _ := s.store.Setting(ctx, "anilist.last_user")
	return id
}

func (s *Server) authLogout(w http.ResponseWriter, r *http.Request) {
	err := s.store.SetSettings(r.Context(), map[string]string{
		"anilist.last_user":      s.lastAniListUser(r.Context()),
		"anilist.token":          "",
		"anilist.expires_at":     "",
		"anilist.user_id":        "",
		"anilist.user_name":      "",
		"anilist.avatar":         "",
		"anilist.score_fmt":      "",
		"anilist.state":          "",
		library.AuthErrorSetting: "",
	})
	if err != nil {
		s.fail(w, "anilist logout", err)
		return
	}

	s.anilist.SetToken("")

	s.log.Info("anilist disconnected")
	send(w, http.StatusOK, map[string]any{"connected": false})
}

func (s *Server) sync(w http.ResponseWriter, r *http.Request) {
	ctx := r.Context()
	userID, err := s.store.SettingInt(ctx, "anilist.user_id")
	if err != nil || userID == 0 {
		send(w, http.StatusPreconditionFailed, map[string]any{"error": "not connected to anilist"})
		return
	}

	mode := store.ImportMode(r.URL.Query().Get("mode"))
	if mode == "" {
		mode = store.ImportMerge
	}

	result, err := s.importer.Run(ctx, userID, mode)
	if err != nil {
		s.fail(w, "import", err)
		return
	}
	send(w, http.StatusOK, result)
}

func randomHex() string {
	b := make([]byte, 16)
	rand.Read(b)
	return hex.EncodeToString(b)
}
