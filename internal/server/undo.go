package server

import (
	"context"
	"encoding/hex"
	"errors"
	"net/http"
	"sync"
	"time"

	"yoru/internal/store"
)

const (
	undoKept  = time.Hour
	undoSteps = 20
)

var errChangedSince = errors.New("This show changed since, so it was left as it is.")

type undoStep struct {
	before, after store.Kept
	at            time.Time
	number        int
}

type undoList struct {
	mu    sync.Mutex
	made  int
	steps map[string]undoStep
}

func (u *undoList) keep(step undoStep) string {
	u.mu.Lock()
	defer u.mu.Unlock()
	u.made++
	step.at, step.number = time.Now(), u.made
	if u.steps == nil {
		u.steps = map[string]undoStep{}
	}
	for token, old := range u.steps {
		if time.Since(old.at) > undoKept {
			delete(u.steps, token)
		}
	}
	for len(u.steps) >= undoSteps {
		oldest := ""
		for token, old := range u.steps {
			if oldest == "" || old.number < u.steps[oldest].number {
				oldest = token
			}
		}
		delete(u.steps, oldest)
	}
	token := hex.EncodeToString(randomBytes(12))
	u.steps[token] = step
	return token
}

func (u *undoList) take(token string) (undoStep, bool) {
	u.mu.Lock()
	defer u.mu.Unlock()
	step, ok := u.steps[token]
	delete(u.steps, token)
	return step, ok && time.Since(step.at) <= undoKept
}

func (s *Server) putBack(ctx context.Context, step undoStep) error {
	now, err := s.store.Keep(ctx, step.before.AnimeID)
	if err != nil {
		return err
	}
	if !now.SameEntry(step.after) {
		return errChangedSince
	}
	if !step.before.Listed && now.Listed {
		if err := s.takeOffList(ctx, step.before.AnimeID); err != nil {
			return err
		}
	}
	return s.store.PutBack(ctx, step.before)
}

func (s *Server) undoUnmark(w http.ResponseWriter, r *http.Request, animeID, episode int, token string) {
	step, ok := s.undos.take(token)
	if !ok || step.before.AnimeID != animeID {
		send(w, http.StatusGone, map[string]any{"error": "It's too late to undo this."})
		return
	}
	err := s.putBack(r.Context(), step)
	if errors.Is(err, errChangedSince) {
		send(w, http.StatusConflict, map[string]any{"error": err.Error()})
		return
	}
	if err != nil {
		s.fail(w, "undo unmark", err)
		return
	}
	s.pushSoon(animeID)
	send(w, http.StatusOK, map[string]any{"animeId": animeID, "episode": episode, "watched": true})
}
