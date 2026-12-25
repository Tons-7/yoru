package server

import (
	"context"
	"os"
	"strconv"
	"sync"
	"time"

	"yoru/internal/transcode"
)

const wholeReadLimit = 20 * time.Minute

var (
	wholeReadLook = 100 * time.Millisecond
	wholeReadWait = 1500 * time.Millisecond
)

type wholeRead struct {
	near chan struct{}
	done chan struct{}
	err  error

	mu   sync.Mutex
	read []float64
}

func (s *Server) wholeSubtitle(ctx context.Context, session *transcode.Session, index int, codec string, at float64, soon bool) (string, error) {
	answerBy := time.After(wholeReadWait)
	dir := session.Dir()
	path := s.subtitles.Path(dir, index, codec)
	if s.subtitleRead(path) {
		return path, nil
	}

	job := s.readWhole(session, index, codec, at, soon)
	if soon {
		select {
		case <-ctx.Done():
			return "", ctx.Err()
		case <-job.near:
		}
		if err := s.readNear(ctx, job, session, index, codec, at); err != nil {
			s.log.Debug("subtitle near the playhead", "session", session.ID, "at", at, "err", err)
		}
		if _, err := os.Stat(path); err == nil {
			select {
			case <-ctx.Done():
				return "", ctx.Err()
			case <-answerBy:
				return path, nil
			case <-job.done:
			}
		}
	}
	select {
	case <-ctx.Done():
		return "", ctx.Err()
	case <-job.done:
	}
	if job.err != nil && s.subtitles.Cues(dir, index, codec) == 0 {
		return "", job.err
	}
	return path, nil
}

func (s *Server) subtitleRead(path string) bool {
	_, err := os.Stat(path)
	return err == nil && s.subtitles.Whole(path)
}

func (s *Server) readWhole(session *transcode.Session, index int, codec string, at float64, soon bool) *wholeRead {
	path := s.subtitles.Path(session.Dir(), index, codec)
	s.wholeMu.Lock()
	defer s.wholeMu.Unlock()
	if job, ok := s.wholeReads[path]; ok {
		return job
	}
	job := &wholeRead{near: make(chan struct{}), done: make(chan struct{})}
	if s.subtitleRead(path) {
		close(job.near)
		close(job.done)
		return job
	}
	s.wholeReads[path] = job

	go func() {
		ctx, cancel := detached(wholeReadLimit)
		defer cancel()
		go s.stopWithSession(ctx, cancel, session)

		if soon {
			if err := s.readNear(ctx, job, session, index, codec, at); err != nil {
				s.log.Debug("subtitle near the playhead", "session", session.ID, "at", at, "err", err)
			}
		}
		close(job.near)

		began := time.Now()
		job.err = s.readAll(ctx, session, index, codec)
		if job.err != nil && ctx.Err() != context.Canceled {
			s.log.Warn("read the whole subtitle track", "session", session.ID, "track", index, "err", job.err)
		} else if job.err == nil {
			s.log.Debug("read the whole subtitle track", "session", session.ID, "track", index, "took", time.Since(began))
		}
		s.wholeMu.Lock()
		delete(s.wholeReads, path)
		s.wholeMu.Unlock()
		close(job.done)
	}()
	return job
}

func (s *Server) readNear(ctx context.Context, job *wholeRead, session *transcode.Session, index int, codec string, at float64) error {
	job.mu.Lock()
	defer job.mu.Unlock()
	for _, read := range job.read {
		if transcode.NearCovers(read, at) {
			return nil
		}
	}
	select {
	case <-job.done:
		return nil
	default:
	}
	err := s.subtitles.ReadNear(ctx, s.readable(ctx, session), session.Dir(), index, codec, at)
	if ctx.Err() == nil {
		job.read = append(job.read, at)
	}
	return err
}

func (s *Server) readAll(ctx context.Context, session *transcode.Session, index int, codec string) error {
	local := s.readable(ctx, session)
	err := s.subtitles.ReadWhole(ctx, local, session.Dir(), index, codec)
	if local == session.Source || ctx.Err() != nil || err == nil && s.subtitles.Cues(session.Dir(), index, codec) > 0 {
		return err
	}
	if s.subtitles.ReadWhole(ctx, session.Source, session.Dir(), index, codec) == nil {
		return nil
	}
	return err
}

func (s *Server) stopWithSession(ctx context.Context, cancel context.CancelFunc, session *transcode.Session) {
	tick := time.NewTicker(wholeReadLook)
	defer tick.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-tick.C:
			if current, ok := s.streams.Peek(session.ID); !ok || current != session {
				cancel()
				return
			}
		}
	}
}

func (s *Server) subtitleStart(ctx context.Context, session *transcode.Session, asked string) float64 {
	if at, err := strconv.ParseFloat(asked, 64); err == nil {
		return max(0, at)
	}
	if animeID, episode, ok := parseSessionID(session.ID); ok {
		if at, err := s.store.ResumeAt(ctx, animeID, strconv.Itoa(episode)); err == nil {
			return at
		}
	}
	return 0
}
