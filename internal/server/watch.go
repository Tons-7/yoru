package server

import (
	"cmp"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"maps"
	"net/http"
	"slices"
	"strconv"
	"strings"
	"time"

	"yoru/internal/anilist"
	"yoru/internal/library"
	"yoru/internal/mal"
	"yoru/internal/player"
	"yoru/internal/store"
)

func decode(w http.ResponseWriter, r *http.Request, out any) bool {
	if err := json.NewDecoder(http.MaxBytesReader(w, r.Body, 1<<16)).Decode(out); err != nil {
		send(w, http.StatusBadRequest, map[string]any{"error": "invalid request body"})
		return false
	}
	return true
}

func epKey(episode int) string { return fmt.Sprint(episode) }

var undoGrace = time.Minute

var playerNotes = map[string]bool{"ended": true, "end-stuck": true, "countdown-cleared": true, "next": true, "previous": true, "subtitles": true}

func (s *Server) playerNote(w http.ResponseWriter, r *http.Request) {
	var body struct {
		AnimeID int            `json:"animeId"`
		Episode int            `json:"episode"`
		Event   string         `json:"event"`
		Detail  map[string]any `json:"detail"`
	}
	if err := json.NewDecoder(http.MaxBytesReader(w, r.Body, 4<<10)).Decode(&body); err != nil || !playerNotes[body.Event] {
		send(w, http.StatusBadRequest, map[string]any{"error": "unknown note"})
		return
	}
	args := []any{"anime", body.AnimeID, "episode", body.Episode, "event", body.Event}
	keys := slices.Sorted(maps.Keys(body.Detail))
	for _, k := range keys[:min(len(keys), 12)] {
		v := fmt.Sprint(body.Detail[k])
		args = append(args, strings.ToValidUTF8(k[:min(len(k), 24)], ""), strings.ToValidUTF8(v[:min(len(v), 80)], ""))
	}
	s.log.Info("player", args...)
	w.WriteHeader(http.StatusNoContent)
}

func (s *Server) progress(w http.ResponseWriter, r *http.Request) {
	var body struct {
		AnimeID  int     `json:"animeId"`
		Episode  int     `json:"episode"`
		Position float64 `json:"position"`
		Duration float64 `json:"duration"`
		Played   float64 `json:"played"`
		Paused   bool    `json:"paused"`
		Final    bool    `json:"final"`
		Still    bool    `json:"still"`
		Friends  int     `json:"friends"`
	}
	if !decode(w, r, &body) {
		return
	}
	if body.AnimeID == 0 || body.Episode <= 0 {
		send(w, http.StatusBadRequest, map[string]any{"error": "animeId and episode are required"})
		return
	}

	ctx := r.Context()
	s.tvMu.Lock()
	key := sessionID(body.AnimeID, body.Episode)
	if _, seen := s.pageReported[key]; !seen {
		maps.DeleteFunc(s.pageReported, func(_ string, at time.Time) bool { return time.Since(at) >= pageWins })
	}
	s.pageReported[key] = time.Now()
	if body.Final {
		delete(s.pageOn, key)
	} else {
		s.pageOn[key] = time.Now()
	}
	s.tvMu.Unlock()
	var watched bool
	var err error
	if body.Still {
		var done map[int]bool
		done, err = s.store.WatchedEpisodes(ctx, body.AnimeID)
		watched = done[body.Episode]
	} else {
		watched, err = s.savePosition(ctx, body.AnimeID, body.Episode, body.Position, body.Duration, body.Played)
	}
	if err != nil {
		s.fail(w, "save playback", err)
		return
	}
	if !body.Final {
		s.maybeReadyNext(ctx, body.AnimeID, body.Episode, body.Position, body.Duration)
	}
	host := fromHost(r)
	s.presence.ReportRoom(ctx, body.AnimeID, body.Episode, body.Friends, body.Position, body.Duration, body.Paused, body.Final, host)
	if !host {
		s.noteWatching(r, body.AnimeID, body.Episode, body.Final || body.Paused)
	}

	send(w, http.StatusOK, map[string]any{"saved": true, "watched": watched})
}

func (s *Server) onAPage(animeID, episode int) bool {
	s.tvMu.Lock()
	defer s.tvMu.Unlock()
	maps.DeleteFunc(s.pageOn, func(_ string, at time.Time) bool { return time.Since(at) >= watchingFor })
	_, on := s.pageOn[sessionID(animeID, episode)]
	return on
}

func (s *Server) savePosition(ctx context.Context, animeID, episode int, position, duration, played float64) (bool, error) {
	return s.saveState(ctx, episode, store.PlaybackState{AnimeID: animeID, Position: position, Duration: duration, Played: played})
}

func (s *Server) saveState(ctx context.Context, episode int, p store.PlaybackState) (bool, error) {
	p.EpKey, p.Ending = epKey(episode), cmp.Or(s.endingFor(ctx, p.AnimeID, episode, p.Duration), p.Ending)
	watched, newly, err := s.store.SavePlaybackFinished(ctx, p)
	if err != nil {
		return false, err
	}
	if newly && s.syncer != nil {
		if err := s.syncer.Watched(ctx, p.AnimeID, episode); err != nil {
			s.log.Warn("sync watched", "anime", p.AnimeID, "err", err)
		}
	}
	return watched, nil
}

func (s *Server) prepare(w http.ResponseWriter, r *http.Request) {
	var body struct {
		AnimeID int `json:"animeId"`
		Episode int `json:"episode"`
		Season  int `json:"season"`
	}
	if !decode(w, r, &body) {
		return
	}
	if body.AnimeID == 0 || body.Episode <= 0 {
		send(w, http.StatusBadRequest, map[string]any{"error": "animeId and episode are required"})
		return
	}
	if s.prefetch == nil {
		send(w, http.StatusOK, map[string]any{"preparing": false})
		return
	}
	if _, starting := s.playback.Stage(body.AnimeID, body.Episode); starting {
		send(w, http.StatusOK, map[string]any{"preparing": false})
		return
	}
	if s.streams != nil {
		if _, live := s.streams.Episode(sessionID(body.AnimeID, body.Episode)); live {
			send(w, http.StatusOK, map[string]any{"preparing": false})
			return
		}
	}

	s.prefetch.PrepareTarget(body.AnimeID, body.Episode, body.Season, s.preferences(r.Context(), body.AnimeID))
	send(w, http.StatusAccepted, map[string]any{"preparing": true})
}

func (s *Server) skips(w http.ResponseWriter, r *http.Request) {
	q := r.URL.Query()
	animeID, _ := strconv.Atoi(q.Get("anime"))
	episode, _ := strconv.Atoi(q.Get("episode"))
	if animeID == 0 || episode <= 0 {
		send(w, http.StatusBadRequest, map[string]any{"error": "anime and episode are required"})
		return
	}
	duration, _ := strconv.Atoi(q.Get("duration"))

	ctx := r.Context()
	prefs, _ := s.store.Prefs(ctx, animeID)
	own, err := s.store.OwnSkips(ctx, animeID, episode)
	if err != nil {
		s.fail(w, "skip ranges", err)
		return
	}

	chapters := s.chapterSkips(animeID, episode, float64(duration), player.SkipNames(prefs.String("playback.skip_chapters")))
	marked, found, elsewhere := player.ForLength(own, float64(duration))
	ranges := player.Merge(marked, chapters)
	sharing := prefs.Bool("skips.share")
	stored, err := s.store.SkipRanges(ctx, animeID, episode)
	if err != nil {
		s.fail(w, "skip ranges", err)
		return
	}
	asking, failed := false, false
	if s.enricher != nil && (sharing || library.SkipsWanted(ranges, stored, prefs)) {
		answered, err := s.enricher.SkipsWithin(ctx, animeID, episode, duration, library.SkipsWait)
		if err != nil {
			s.log.Debug("fetch skip times", "anime", animeID, "err", err)
		}
		asking, failed = !answered, err != nil
		if stored, err = s.store.SkipRanges(ctx, animeID, episode); err != nil {
			s.fail(w, "skip ranges", err)
			return
		}
	}
	ranges = player.Merge(ranges, stored)
	if sharing && !asking && !failed && len(marked) > 0 {
		go s.shareMarks(animeID, episode)
	}
	if sharing && !asking && s.enricher != nil && duration > 0 {
		for _, c := range chapters {
			if !player.HasPart(stored, c.Part()) {
				go s.shareSkip(animeID, episode, c, float64(duration))
			}
		}
	}
	ranges = player.Merge(ranges, found)

	var missing []string
	for _, part := range []string{"op", "ed"} {
		if !player.HasPart(ranges, part) && !s.store.FoundRejected(ctx, animeID, episode, part) {
			missing = append(missing, part)
		}
	}
	finding := asking || s.findSkipsSoon(animeID, episode, missing)
	send(w, http.StatusOK, map[string]any{
		"ranges":  player.Merge(ranges, elsewhere),
		"finding": finding,
		"later":   !finding && s.findSkipsLater(animeID, episode, missing),
		"failed":  failed,
		"share":   sharing,
	})
}

func (s *Server) endingFor(ctx context.Context, animeID, episode int, duration float64) float64 {
	prefs, err := s.store.Prefs(ctx, animeID)
	if err != nil || prefs.String("sync.progress_at") != store.EndingThreshold {
		return 0
	}
	own, _ := s.store.OwnSkips(ctx, animeID, episode)
	stored, _ := s.store.SkipRanges(ctx, animeID, episode)
	marked, found, elsewhere := player.ForLength(own, duration)
	return player.EndingStart(player.Merge(marked, s.chapterSkips(animeID, episode, duration, nil), stored, found, elsewhere))
}

func (s *Server) shareSkip(animeID, episode int, r player.SkipRange, length float64) {
	ctx, cancel := detached(time.Minute)
	defer cancel()
	if err := s.enricher.ShareSkip(ctx, animeID, episode, r, length); err != nil {
		s.log.Debug("share skip time", "anime", animeID, "episode", episode, "err", err)
	}
}

func (s *Server) chapterSkips(animeID, episode int, length float64, names []string) []player.SkipRange {
	if s.streams == nil {
		return nil
	}
	session, ok := s.streams.EpisodeOf(sessionID(animeID, episode), length)
	if !ok || session.Info == nil {
		return nil
	}

	var out []player.SkipRange
	for _, c := range session.Info.Chapters {
		if kind := player.ChapterKind(c.Kind, c.Title, names); kind != "" {
			out = append(out, player.SkipRange{Kind: kind, Start: c.Start, End: c.End, Source: "chapters"})
		}
	}
	return out
}

func (s *Server) setWatched(w http.ResponseWriter, r *http.Request) {
	var body struct {
		AnimeID  int   `json:"animeId"`
		Episode  int   `json:"episode"`
		Watched  *bool `json:"watched"`
		Undoable bool  `json:"undoable"`
		Through  int   `json:"through"`

		Undo *store.BeforeMark `json:"undo"`
		Kept string            `json:"kept"`
	}
	if !decode(w, r, &body) {
		return
	}
	if body.AnimeID == 0 || body.Episode <= 0 {
		send(w, http.StatusBadRequest, map[string]any{"error": "animeId and episode are required"})
		return
	}
	if body.Kept != "" {
		s.undoUnmark(w, r, body.AnimeID, body.Episode, body.Kept)
		return
	}
	if body.Undo != nil {
		s.undoWatched(w, r, body.AnimeID, body.Episode, *body.Undo)
		return
	}

	ctx := r.Context()
	watched := body.Watched == nil || *body.Watched
	answer := map[string]any{"animeId": body.AnimeID, "episode": body.Episode, "watched": watched}

	var err error
	if watched && body.Undoable {
		before, err := s.store.BeforeMark(ctx, body.AnimeID, body.Episode)
		if err != nil {
			s.fail(w, "set watched", err)
			return
		}
		answer["undo"] = before
	}
	var unmarked undoStep
	if !watched && body.Undoable {
		if unmarked.before, err = s.store.Keep(ctx, body.AnimeID); err != nil {
			s.fail(w, "set watched", err)
			return
		}
	}
	if watched && body.Undoable && s.cache != nil {
		s.cache.HoldAutoDelete(body.AnimeID, undoGrace)
	}
	if watched {
		_, err = s.store.MarkWatched(ctx, body.AnimeID, body.Episode)
	} else if body.Through >= body.Episode {
		err = s.store.UnwatchRun(ctx, body.AnimeID, body.Episode, body.Through)
	} else {
		err = s.store.Unwatch(ctx, body.AnimeID, body.Episode)
	}
	if err != nil {
		s.fail(w, "set watched", err)
		return
	}
	if !watched && body.Undoable {
		if unmarked.after, err = s.store.Keep(ctx, body.AnimeID); err != nil {
			s.log.Warn("no undo for unmarking", "anime", body.AnimeID, "err", err)
		} else {
			answer["kept"] = s.undos.keep(unmarked)
		}
	}
	s.pushSoon(body.AnimeID)
	if watched && s.cache != nil {
		autoDelete := func(ctx context.Context) {
			if _, err := s.cache.AutoDelete(ctx, body.AnimeID); err != nil {
				s.log.Warn("auto-delete watched", "anime", body.AnimeID, "err", err)
			}
		}
		wait := time.Duration(0)
		if body.Undoable {
			wait = undoGrace
		}
		time.AfterFunc(wait, func() {
			ctx, cancel := detached(time.Minute)
			defer cancel()
			autoDelete(ctx)
		})
	}
	send(w, http.StatusOK, answer)
}

func (s *Server) undoWatched(w http.ResponseWriter, r *http.Request, animeID, episode int, before store.BeforeMark) {
	if before.Status != "" && !store.ValidStatus(before.Status) || before.Progress < 0 || before.Repeat < 0 {
		send(w, http.StatusBadRequest, map[string]any{"error": "nothing to undo"})
		return
	}
	ctx := r.Context()
	if err := s.store.UndoMark(ctx, animeID, episode, before); err != nil {
		s.fail(w, "undo watched", err)
		return
	}
	if before.Listed {
		s.pushSoon(animeID)
	} else {
		if err := s.takeOffListAgain(ctx, animeID, before.Followed); err != nil {
			s.log.Warn("undo watched", "anime", animeID, "err", err)
			send(w, http.StatusBadGateway, map[string]any{"error": err.Error()})
			return
		}
	}
	send(w, http.StatusOK, map[string]any{"animeId": animeID, "episode": episode, "watched": before.Watched})
}

func (s *Server) takeOffListAgain(ctx context.Context, animeID int, followed bool) error {
	prefs, err := s.store.AnimePrefs(ctx, animeID)
	if err != nil {
		return err
	}
	if err := s.takeOffList(ctx, animeID); err != nil {
		return err
	}
	for _, key := range []string{"autodownload.enabled", "autodownload.want"} {
		if prefs[key] == "" {
			continue
		}
		if err := s.store.SetAnimePref(ctx, animeID, key, prefs[key]); err != nil {
			s.log.Warn("automatic downloads after undo", "anime", animeID, "err", err)
		}
	}
	if followed {
		if err := s.store.SetFollow(ctx, animeID, true); err != nil {
			s.log.Warn("follow after undo", "anime", animeID, "err", err)
		}
	}
	return nil
}

func (s *Server) pushSoon(animeID int) {
	if s.syncer == nil {
		return
	}
	go func() {
		ctx, cancel := detached(2 * time.Minute)
		defer cancel()
		if err := s.syncer.PushOne(ctx, animeID); err != nil {
			s.log.Warn("push change", "anime", animeID, "err", err)
		}
	}()
}

func (s *Server) setScore(w http.ResponseWriter, r *http.Request) {
	var body struct {
		AnimeID int `json:"animeId"`
		Score   int `json:"score"`
	}
	if !decode(w, r, &body) {
		return
	}
	if body.AnimeID == 0 {
		send(w, http.StatusBadRequest, map[string]any{"error": "animeId is required"})
		return
	}
	if body.Score < 0 || body.Score > 100 {
		send(w, http.StatusBadRequest, map[string]any{"error": "score must be 0-100"})
		return
	}
	if err := s.store.SetScore(r.Context(), body.AnimeID, body.Score); err != nil {
		s.fail(w, "set score", err)
		return
	}
	s.pushSoon(body.AnimeID)
	send(w, http.StatusOK, map[string]any{"animeId": body.AnimeID, "score": body.Score})
}

func (s *Server) setStatus(w http.ResponseWriter, r *http.Request) {
	var body struct {
		AnimeID int    `json:"animeId"`
		Status  string `json:"status"`
		Score   *int   `json:"score"`
		OnlyNew bool   `json:"onlyNew"`
	}
	if !decode(w, r, &body) {
		return
	}
	if body.AnimeID == 0 {
		send(w, http.StatusBadRequest, map[string]any{"error": "animeId is required"})
		return
	}
	if !store.ValidStatus(body.Status) {
		send(w, http.StatusBadRequest, map[string]any{
			"error": "unknown status", "allowed": store.ListStatuses,
		})
		return
	}

	score := -1
	if body.Score != nil {
		score = *body.Score
		if score < 0 || score > 100 {
			send(w, http.StatusBadRequest, map[string]any{"error": "score must be 0-100"})
			return
		}
	}

	ctx := r.Context()
	if body.OnlyNew {
		entry, err := s.store.ListEntry(ctx, body.AnimeID)
		if err != nil {
			s.fail(w, "read list entry", err)
			return
		}
		if entry.Status != "" {
			send(w, http.StatusOK, map[string]any{"animeId": body.AnimeID, "status": entry.Status})
			return
		}
	}
	if err := s.changeStatus(ctx, body.AnimeID, body.Status, score); err != nil {
		s.fail(w, "set status", err)
		return
	}

	s.pushSoon(body.AnimeID)
	send(w, http.StatusOK, s.withNotify(ctx, body.AnimeID, map[string]any{"animeId": body.AnimeID, "status": body.Status}))
}

func (s *Server) changeStatus(ctx context.Context, animeID int, status string, score int) error {
	before, err := s.store.ListEntry(ctx, animeID)
	if err != nil {
		return err
	}
	if err := s.store.SetListStatus(ctx, animeID, status, score); err != nil {
		return err
	}
	watching := status == store.StatusCurrent || status == store.StatusRepeating
	stillPlanned := status == "PLANNING" && (before.Status == "" || before.Status == "PLANNING")
	if watching || stillPlanned {
		return nil
	}
	if err := s.store.Unfollow(ctx, animeID); err != nil {
		s.log.Warn("follow on status change", "anime", animeID, "err", err)
	}
	return nil
}

func (s *Server) withNotify(ctx context.Context, animeID int, answer map[string]any) map[string]any {
	if f, err := s.store.FollowOf(ctx, animeID); err == nil {
		answer["notify"] = f
	}
	return answer
}

func (s *Server) removeStatus(w http.ResponseWriter, r *http.Request) {
	animeID, err := strconv.Atoi(r.PathValue("id"))
	if err != nil || animeID == 0 {
		send(w, http.StatusBadRequest, map[string]any{"error": "anime id is required"})
		return
	}
	take := s.takeOffList
	if undo := r.URL.Query().Get("undo"); undo != "" {
		take = func(ctx context.Context, animeID int) error {
			return s.takeOffListAgain(ctx, animeID, undo == "followed")
		}
	}
	if err := take(r.Context(), animeID); err != nil {
		s.log.Warn("remove from list", "anime", animeID, "err", err)
		send(w, http.StatusBadGateway, map[string]any{"error": removeReason(r.Context(), err)})
		return
	}
	send(w, http.StatusOK, s.withNotify(r.Context(), animeID, map[string]any{"animeId": animeID, "removed": true}))
}

func (s *Server) takeOffList(ctx context.Context, animeID int) error {
	if s.syncer != nil {
		return s.syncer.Remove(ctx, animeID)
	}
	return s.store.RemoveListEntry(ctx, animeID)
}

func removeReason(ctx context.Context, err error) string {
	fromMAL := strings.HasPrefix(err.Error(), "remove from MyAnimeList")
	switch {
	case errors.Is(err, library.ErrMALReconnect):
		return "MyAnimeList needs you to sign in again. Reconnect it in Settings, then remove the show."
	case errors.Is(err, library.ErrReconnect):
		return "AniList needs you to sign in again. Reconnect it in Settings, then remove the show."
	case fromMAL && mal.Unreachable(err):
		return "MyAnimeList isn't answering, so the show is still on your list. Try again later."
	case strings.HasPrefix(err.Error(), "remove from AniList") && (errors.Is(err, anilist.ErrBusy) || anilist.Unreachable(ctx, err)):
		return "AniList isn't answering, so the show is still on your list. Try again later."
	}
	return "Couldn't remove the show, so it's still on your list. Check your accounts in Settings and try again."
}

func (s *Server) dismissResume(w http.ResponseWriter, r *http.Request) {
	var body struct {
		AnimeID int  `json:"animeId"`
		Episode int  `json:"episode"`
		Undo    bool `json:"undo"`
	}
	if !decode(w, r, &body) {
		return
	}
	if body.AnimeID == 0 || body.Episode <= 0 {
		send(w, http.StatusBadRequest, map[string]any{"error": "animeId and episode are required"})
		return
	}

	if body.Undo {
		if err := s.store.UndismissResume(r.Context(), body.AnimeID, epKey(body.Episode)); err != nil {
			s.fail(w, "bring back resume", err)
			return
		}
		send(w, http.StatusOK, map[string]any{"dismissed": false})
		return
	}
	if err := s.store.DismissResume(r.Context(), body.AnimeID, epKey(body.Episode)); err != nil {
		s.fail(w, "dismiss resume", err)
		return
	}
	send(w, http.StatusOK, map[string]any{"dismissed": true})
}
