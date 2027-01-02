package server

import (
	"context"
	"net/http"
	"strings"

	"yoru/internal/anilist"
	"yoru/internal/config"
	"yoru/internal/library"
	"yoru/internal/mal"
	"yoru/internal/store"
)

type trackerStatus struct {
	Provider       string `json:"provider"`
	Name           string `json:"name"`
	ClientID       string `json:"clientId"`
	HasSecret      bool   `json:"hasSecret"`
	Configured     bool   `json:"configured"`
	Connected      bool   `json:"connected"`
	Reconnect      bool   `json:"reconnect"`
	User           string `json:"user,omitempty"`
	Redirect       string `json:"redirect"`
	Register       string `json:"register"`
	SecretRequired bool   `json:"secretRequired"`
	OwnKeys        bool   `json:"ownKeys"`
	TokenURL       string `json:"tokenUrl,omitempty"`
	Straight       bool   `json:"straight,omitempty"`
	ScoreFormat    string `json:"scoreFormat,omitempty"`
}

func sharedMALClient(cfg config.Config) (id, secret string) {
	if cfg.MAL.ClientID != "" {
		return cfg.MAL.ClientID, cfg.MAL.ClientSecret
	}
	if cfg.MALRedirectURI() == mal.YoruRedirectURI {
		return mal.YoruClientID, ""
	}
	return "", ""
}

func MALCredentials(ctx context.Context, st *store.Store, cfg config.Config) (id, secret string) {
	if id, _ = st.Setting(ctx, "mal.client_id"); id == "" {
		return sharedMALClient(cfg)
	}
	secret, _ = st.Setting(ctx, "mal.client_secret")
	return id, secret
}

func (s *Server) trackers(w http.ResponseWriter, r *http.Request) {
	ctx := r.Context()

	anilistID, anilistSecret := s.anilistCreds(ctx)
	anilistUser, _ := s.store.Setting(ctx, "anilist.user_name")
	anilistToken, _ := s.store.Setting(ctx, "anilist.token")
	anilistFormat, _ := s.store.Setting(ctx, "anilist.score_fmt")
	authError, _ := s.store.Setting(ctx, library.AuthErrorSetting)

	list := []trackerStatus{{
		Provider:       "anilist",
		Name:           "AniList",
		ClientID:       anilistID,
		HasSecret:      anilistSecret != "",
		Configured:     anilistID != "",
		Connected:      anilistToken != "",
		Reconnect:      anilistToken != "" && authError != "",
		User:           anilistUser,
		Redirect:       s.cfg.RedirectURI(),
		Register:       "https://anilist.co/settings/developer",
		SecretRequired: true,
		ScoreFormat:    anilistFormat,
	}}
	if anilist.YoruClientID != "" {
		list[0].TokenURL = s.anilist.AuthorizeTokenURL(anilist.YoruClientID, "")
		list[0].Straight = s.comesStraightBack(anilistID)
		saved, _ := s.store.Setting(ctx, "anilist.client_id")
		list[0].OwnKeys = saved != ""
	}

	mal := trackerStatus{
		Provider: "mal",
		Name:     "MyAnimeList",
		Redirect: s.cfg.MALRedirectURI(),
		Register: "https://myanimelist.net/apiconfig",
	}
	if s.mal != nil {
		secret, _ := s.store.Setting(ctx, "mal.client_secret")
		mal.ClientID = s.mal.ClientID()
		mal.HasSecret = secret != ""
		saved, _ := s.store.Setting(ctx, "mal.client_id")
		shared, _ := sharedMALClient(s.cfg)
		mal.OwnKeys = saved != "" && shared != ""
		mal.Configured = s.mal.Configured()
		mal.Connected = s.mal.Authenticated()
		if mal.Connected {
			mal.ScoreFormat = "POINT_10"
		}
		malError, _ := s.store.Setting(ctx, library.MALAuthErrorSetting)
		mal.Reconnect = mal.Connected && malError != ""
		mal.User, _ = s.store.Setting(ctx, "mal.user_name")
	}
	list = append(list, mal)

	send(w, http.StatusOK, map[string]any{"trackers": list})
}

func (s *Server) setTracker(w http.ResponseWriter, r *http.Request) {
	var body struct {
		Provider     string  `json:"provider"`
		ClientID     string  `json:"clientId"`
		ClientSecret *string `json:"clientSecret"`
	}
	if !decode(w, r, &body) {
		return
	}

	var prefix string
	switch body.Provider {
	case "anilist":
		prefix = "anilist."
	case "mal":
		prefix = "mal."
	default:
		send(w, http.StatusBadRequest, map[string]any{"error": "unknown provider"})
		return
	}

	ctx := r.Context()
	id := strings.TrimSpace(body.ClientID)
	values := map[string]string{prefix + "client_id": id}
	if body.ClientSecret != nil {
		values[prefix+"client_secret"] = strings.TrimSpace(*body.ClientSecret)
	}
	if id == "" {
		values[prefix+"client_secret"] = ""
	}
	if err := s.store.SetSettings(ctx, values); err != nil {
		s.fail(w, "save credentials", err)
		return
	}

	if body.Provider == "mal" && s.mal != nil {
		s.mal.SetCredentials(MALCredentials(ctx, s.store, s.cfg))
	}

	s.log.Info("tracker credentials saved", "provider", body.Provider, "configured", id != "")
	s.trackers(w, r)
}
