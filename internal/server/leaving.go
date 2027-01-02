package server

import (
	"context"
	"net/http"
	"sync"
	"time"
)

const leftRemembered = time.Minute

type leaving struct {
	mu    sync.Mutex
	plays map[string]context.CancelFunc
}

func (l *leaving) start(ctx context.Context, ticket string) (context.Context, func()) {
	ctx, cancel := context.WithCancel(ctx)
	if ticket == "" || len(ticket) > 64 {
		return ctx, cancel
	}
	l.mu.Lock()
	defer l.mu.Unlock()
	if _, left := l.plays[ticket]; left {
		cancel()
		return ctx, cancel
	}
	if l.plays == nil {
		l.plays = map[string]context.CancelFunc{}
	}
	l.plays[ticket] = cancel
	return ctx, func() {
		cancel()
		l.forget(ticket)
	}
}

func (l *leaving) leave(ticket string) {
	l.mu.Lock()
	defer l.mu.Unlock()
	if cancel := l.plays[ticket]; cancel != nil {
		cancel()
		return
	}
	if l.plays == nil {
		l.plays = map[string]context.CancelFunc{}
	}
	l.plays[ticket] = nil
	time.AfterFunc(leftRemembered, func() { l.forget(ticket) })
}

func (l *leaving) forget(ticket string) {
	l.mu.Lock()
	delete(l.plays, ticket)
	l.mu.Unlock()
}

func (s *Server) leavePlay(w http.ResponseWriter, r *http.Request) {
	var body struct {
		Ticket string `json:"ticket"`
	}
	if !decode(w, r, &body) {
		return
	}
	if body.Ticket == "" || len(body.Ticket) > 64 {
		send(w, http.StatusBadRequest, map[string]any{"error": "Which start?"})
		return
	}
	s.starts.leave(body.Ticket)
	send(w, http.StatusOK, map[string]any{"left": true})
}
