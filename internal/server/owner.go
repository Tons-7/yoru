package server

import (
	"context"
	"net/http"
	"net/url"
	"runtime"
	"strings"

	"yoru/internal/owner"
)

type knownOwner struct{}

func (s *Server) judge(next http.Handler) http.Handler {
	if !s.owner.Needed() {
		return next
	}
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		known := s.owner.Knows(r)
		r = r.WithContext(context.WithValue(r.Context(), knownOwner{}, known))
		r.Header.Del(owner.Header)
		if !known {
			for _, name := range proxyHeaders {
				r.Header.Del(name)
			}
		}
		if r.URL.Path == "/api/health" {
			if answer := s.owner.Answer(r.Header.Get(owner.AskHeader)); answer != "" {
				w.Header().Set(owner.AnswerHeader, answer)
			}
		}
		next.ServeHTTP(w, r)
	})
}

func stranger(r *http.Request) bool {
	known, judged := r.Context().Value(knownOwner{}).(bool)
	if !judged {
		return runtime.GOOS == "android"
	}
	return !known
}

const phoneApp = "app.yoru.phone"

var signInPages = map[string]bool{
	"/callback": true, "/mal/callback": true, "/signed-in/anilist": true, "/signed-in/mal": true,
}

func (s *Server) browserSignsIn(r *http.Request) bool {
	return s.owner.Needed() && r.Method == http.MethodGet && signInPages[r.URL.Path] &&
		isLoopback(r.RemoteAddr) && loopbackHost(r.Host) && !relayed(r) && (sameOrigin(r) || topLevelNavigation(r))
}

func (s *Server) signInOnly(next http.HandlerFunc) http.HandlerFunc {
	here := hostOnly(next)
	return func(w http.ResponseWriter, r *http.Request) {
		if s.browserSignsIn(r) {
			next(w, r)
			return
		}
		here(w, r)
	}
}

func (s *Server) backToApp(provider, why string) string {
	place := "signed-in/" + provider
	if why != "" {
		place += "?why=" + why
	}
	if !s.owner.Needed() {
		return "/" + place
	}
	page := strings.TrimSuffix(s.cfg.RedirectURI(), "callback") + place
	return "intent://" + place + "#Intent;scheme=yoru;package=" + phoneApp +
		";S.browser_fallback_url=" + url.QueryEscape(page) + ";end"
}
