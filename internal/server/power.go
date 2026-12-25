package server

import (
	"context"
	"errors"
	"io"
	"net/http"
	"sync/atomic"
	"time"

	"yoru/internal/power"
)

const (
	awakeCheck  = 30 * time.Second
	awakeLinger = 2 * time.Minute
)

func (s *Server) awakeProblem() string {
	if k := s.awake.Load(); k != nil {
		return k.Problem()
	}
	return ""
}

func (s *Server) KeepAwake(ctx context.Context, k *power.Keeper) {
	s.awake.Store(k)
	tick := time.NewTicker(awakeCheck)
	defer tick.Stop()
	var busyAt time.Time
	var why string
	for {
		if reason := s.awakeReason(ctx); reason != "" {
			busyAt, why = time.Now(), reason
		}
		if time.Since(busyAt) < awakeLinger {
			k.Set(why)
		} else {
			k.Set("")
		}
		select {
		case <-ctx.Done():
			k.Set("")
			return
		case <-tick.C:
		}
	}
}

func (s *Server) awakeReason(ctx context.Context) string {
	prefs, err := s.store.Prefs(ctx, 0)
	if err != nil {
		return ""
	}
	if prefs.Bool("power.awake_watching") && s.othersWatching() {
		return "another device is watching"
	}
	if prefs.Bool("power.awake_downloading") && s.downloadsMoving(ctx) {
		return "downloads are running"
	}
	return ""
}

const readingFor = 5 * time.Minute

type sentWriter struct {
	http.ResponseWriter
	at *atomic.Int64
}

func (w sentWriter) Write(b []byte) (int, error) {
	n, err := w.ResponseWriter.Write(b)
	w.at.Store(time.Now().Unix())
	return n, err
}

func (w sentWriter) ReadFrom(src io.Reader) (int64, error) {
	var total int64
	for {
		n, err := io.CopyN(w.ResponseWriter, src, 1<<20)
		total += n
		if n > 0 {
			w.at.Store(time.Now().Unix())
		}
		if errors.Is(err, io.EOF) {
			return total, nil
		}
		if err != nil {
			return total, err
		}
	}
}

func (w sentWriter) Unwrap() http.ResponseWriter { return w.ResponseWriter }

func (s *Server) serving(w http.ResponseWriter) (http.ResponseWriter, func()) {
	s.linkReads.Add(1)
	s.linkSentAt.Store(time.Now().Unix())
	return sentWriter{w, &s.linkSentAt}, func() {
		s.linkReads.Add(-1)
		s.linkReadAt.Store(time.Now().Unix())
	}
}

func (s *Server) linkInUse() bool {
	return s.linkReads.Load() > 0 && time.Since(time.Unix(s.linkSentAt.Load(), 0)) < readingFor ||
		time.Since(time.Unix(s.linkReadAt.Load(), 0)) < watchingFor
}

func (s *Server) othersWatching() bool {
	if s.linkInUse() {
		return true
	}
	s.watchingMu.Lock()
	defer s.watchingMu.Unlock()
	for _, v := range s.watching {
		if time.Since(v.at) <= watchingFor {
			return true
		}
	}
	return false
}

func (s *Server) downloadsMoving(ctx context.Context) bool {
	if s.cache == nil {
		return false
	}
	progress, _ := s.cache.Progress(ctx)
	for _, p := range progress {
		if !p.Finished && !p.Paused && p.Mbps > 0 {
			return true
		}
	}
	return false
}
