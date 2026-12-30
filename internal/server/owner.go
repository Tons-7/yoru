package server

import (
	"context"
	"net/http"
	"runtime"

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
