package server

import (
	"context"
	"encoding/hex"
	"errors"
	"net/http"
	"slices"
	"sync"
	"time"

	"yoru/internal/store"
)

const (
	mostAtOnce   = 2000
	mostRemoved  = 50
	undoKept     = time.Hour
	undoSteps    = 20
	pushedByHand = 3
	pushRound    = 100
)

const (
	doStatus    = "status"
	doFavourite = "favourite"
	doUpNext    = "upNext"
	doRemove    = "remove"
)

var (
	errChangedSince = errors.New("This show changed since, so it was left as it is.")
	errNothingNext  = errors.New("There's no next episode yet.")
	errNotChanged   = errors.New("Couldn't change this show. Try again.")
)

type undoShow struct {
	before, after store.Kept
	added         int
}

type undoStep struct {
	action string
	at     time.Time
	number int
	shows  []undoShow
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

func undoGone(w http.ResponseWriter) {
	send(w, http.StatusGone, map[string]any{"error": "It's too late to undo this."})
}

type notChanged struct {
	AnimeID int    `json:"animeId"`
	Title   string `json:"title"`
	Error   string `json:"error"`
}

func (s *Server) changeMany(w http.ResponseWriter, r *http.Request) {
	var body struct {
		AnimeIDs []int  `json:"animeIds"`
		Action   string `json:"action"`
		Value    string `json:"value"`
		Undo     string `json:"undo"`
	}
	if !decode(w, r, &body) {
		return
	}
	if body.Undo != "" {
		s.undoMany(w, r, body.Undo)
		return
	}
	slices.Sort(body.AnimeIDs)
	ids := slices.Compact(body.AnimeIDs)
	most := mostAtOnce
	if body.Action == doRemove {
		most = mostRemoved
	}
	if len(ids) == 0 || slices.Contains(ids, 0) {
		send(w, http.StatusBadRequest, map[string]any{"error": "animeIds are required"})
		return
	}
	if len(ids) > most {
		send(w, http.StatusBadRequest, map[string]any{"error": "Too many shows at once.", "max": most})
		return
	}
	switch {
	case body.Action == doStatus && !store.ValidStatus(body.Value):
		send(w, http.StatusBadRequest, map[string]any{"error": "unknown status", "allowed": store.ListStatuses})
		return
	case body.Action == doFavourite && body.Value != "true" && body.Value != "false":
		send(w, http.StatusBadRequest, map[string]any{"error": "invalid value", "allowed": []string{"true", "false"}})
		return
	case !slices.Contains([]string{doStatus, doFavourite, doUpNext, doRemove}, body.Action):
		send(w, http.StatusBadRequest, map[string]any{"error": "unknown action",
			"allowed": []string{doStatus, doFavourite, doUpNext, doRemove}})
		return
	}

	ctx := r.Context()
	step := undoStep{action: body.Action}
	failed := map[int]error{}
	for _, id := range ids {
		show, err := s.changeShow(ctx, id, body.Action, body.Value)
		if err != nil {
			failed[id] = err
			continue
		}
		step.shows = append(step.shows, show)
	}
	answer := s.manyAnswer(ctx, len(step.shows), failed)
	if body.Action == doStatus {
		s.pushMany(step.shows)
	}
	if body.Action != doRemove && len(step.shows) > 0 {
		answer["undo"] = s.undos.keep(step)
	}
	send(w, http.StatusOK, answer)
}

func (s *Server) manyAnswer(ctx context.Context, changed int, failed map[int]error) map[string]any {
	out := []notChanged{}
	ids := make([]int, 0, len(failed))
	for id := range failed {
		ids = append(ids, id)
	}
	slices.Sort(ids)
	cards, err := s.store.ShowCards(ctx, ids)
	if err != nil {
		s.log.Warn("titles of shows that didn't change", "err", err)
	}
	for _, id := range ids {
		out = append(out, notChanged{AnimeID: id, Title: cards[id].Title, Error: failed[id].Error()})
	}
	return map[string]any{"changed": changed, "failed": out}
}

func (s *Server) changeShow(ctx context.Context, id int, action, value string) (undoShow, error) {
	if action == doRemove {
		if err := s.takeOffList(ctx, id); err != nil {
			s.log.Warn("remove from list", "anime", id, "err", err)
			return undoShow{}, errors.New(removeReason(ctx, err))
		}
		return undoShow{}, nil
	}
	show := undoShow{}
	err := func() (err error) {
		if show.before, err = s.store.Keep(ctx, id); err != nil {
			return err
		}
		switch action {
		case doStatus:
			err = s.changeStatus(ctx, id, value, -1)
		case doFavourite:
			on := value == "true"
			err = s.store.PatchBookmark(ctx, id, store.BookmarkPatch{Favourite: &on})
		case doUpNext:
			show.added, err = s.queueNext(ctx, id)
		}
		if err != nil {
			return err
		}
		show.after, err = s.store.Keep(ctx, id)
		return err
	}()
	if err == nil || errors.Is(err, errNothingNext) {
		return show, err
	}
	s.log.Warn("change one of many shows", "anime", id, "action", action, "err", err)
	return undoShow{}, errNotChanged
}

func (s *Server) queueNext(ctx context.Context, id int) (int, error) {
	entry, err := s.store.ListEntry(ctx, id)
	if err != nil {
		return 0, err
	}
	next, err := s.store.NextEpisode(ctx, id, entry.Progress)
	if err != nil {
		return 0, err
	}
	if next == 0 {
		return 0, errNothingNext
	}
	if added, err := s.store.AddUpNext(ctx, id, next); err != nil || !added {
		return 0, err
	}
	return next, nil
}

func (s *Server) undoMany(w http.ResponseWriter, r *http.Request, token string) {
	step, ok := s.undos.take(token)
	if !ok {
		undoGone(w)
		return
	}
	ctx := r.Context()
	failed := map[int]error{}
	var back, again []undoShow
	for _, show := range step.shows {
		err := s.undoShow(ctx, step.action, show)
		if err == nil {
			back = append(back, show)
			continue
		}
		failed[show.before.AnimeID] = err
		if !errors.Is(err, errChangedSince) {
			again = append(again, show)
		}
	}
	answer := s.manyAnswer(ctx, len(back), failed)
	if len(again) > 0 {
		answer["undo"] = s.undos.keep(undoStep{action: step.action, shows: again})
	}
	if step.action == doStatus {
		s.pushMany(slices.DeleteFunc(back, func(show undoShow) bool { return !show.before.Listed }))
	}
	send(w, http.StatusOK, answer)
}

func (s *Server) undoShow(ctx context.Context, action string, show undoShow) error {
	id := show.before.AnimeID
	var err error
	switch action {
	case doFavourite:
		err = s.store.PatchBookmark(ctx, id, store.BookmarkPatch{Favourite: &show.before.Favourite})
	case doUpNext:
		if show.added > 0 {
			err = s.store.RemoveUpNext(ctx, id, show.added)
		}
	default:
		err = s.putBack(ctx, show)
	}
	if err == nil || errors.Is(err, errChangedSince) {
		return err
	}
	s.log.Warn("undo one of many shows", "anime", id, "action", action, "err", err)
	return errNotChanged
}

func (s *Server) putBack(ctx context.Context, show undoShow) error {
	now, err := s.store.Keep(ctx, show.before.AnimeID)
	if err != nil {
		return err
	}
	if !now.SameEntry(show.after) {
		return errChangedSince
	}
	if !show.before.Listed && now.Listed {
		if err := s.takeOffList(ctx, show.before.AnimeID); err != nil {
			return err
		}
	}
	return s.store.PutBack(ctx, show.before)
}

func (s *Server) undoUnmark(w http.ResponseWriter, r *http.Request, animeID, episode int, token string) {
	step, ok := s.undos.take(token)
	if !ok || len(step.shows) != 1 || step.shows[0].before.AnimeID != animeID {
		undoGone(w)
		return
	}
	err := s.putBack(r.Context(), step.shows[0])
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

func (s *Server) pushMany(shows []undoShow) {
	if len(shows) <= pushedByHand || s.jobs == nil {
		for _, show := range shows {
			s.pushSoon(show.before.AnimeID)
		}
		return
	}
	names := retimes["sync.poll_seconds"]
	go func() {
		for range (len(shows) + pushRound - 1) / pushRound {
			for range 600 {
				if !s.jobs.Busy(names...) {
					break
				}
				time.Sleep(time.Second)
			}
			for _, name := range names {
				if err := s.jobs.Trigger(name); err != nil {
					s.log.Debug("push many changes", "job", name, "err", err)
				}
			}
		}
	}()
}
