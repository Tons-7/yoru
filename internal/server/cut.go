package server

import (
	"net/http"
	"strings"
	"sync"
	"time"
)

type remoteRequest struct {
	device, link string
	lan          bool
	w            http.ResponseWriter
}

type remoteRequests struct {
	mu   sync.Mutex
	open map[*remoteRequest]bool
}

func (rr *remoteRequests) track(w http.ResponseWriter, r *http.Request) func() {
	req := &remoteRequest{device: requestDevice(r), w: w, lan: !isLoopback(r.RemoteAddr) || stranger(r)}
	if strings.HasPrefix(r.URL.Path, "/x/") || strings.HasPrefix(r.URL.Path, "/c/") {
		req.link, _, _ = strings.Cut(r.URL.Path[len("/x/"):], "/")
	}
	rr.mu.Lock()
	if rr.open == nil {
		rr.open = map[*remoteRequest]bool{}
	}
	rr.open[req] = true
	rr.mu.Unlock()
	return func() {
		rr.mu.Lock()
		delete(rr.open, req)
		rr.mu.Unlock()
	}
}

func (rr *remoteRequests) cut(which func(*remoteRequest) bool) {
	rr.mu.Lock()
	defer rr.mu.Unlock()
	for req := range rr.open {
		if which(req) {
			http.NewResponseController(req.w).SetWriteDeadline(time.Now())
		}
	}
}

func (s *Server) cutDevice(id string) {
	s.grantCuts.Store(id, s.grantEpoch.Add(1))
	now := time.Now()
	s.remote.cut(func(req *remoteRequest) bool {
		if req.link == "" || req.device == id {
			return req.device == id
		}
		_, opens := s.openGrant(req.link, now)
		return !opens
	})
}

func (rr *remoteRequests) cutNetwork() {
	rr.cut(func(req *remoteRequest) bool { return req.lan })
}
