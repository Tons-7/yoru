package server

import (
	"context"
	"errors"
	"maps"
	"net/http"
	"strconv"
	"sync"
	"time"

	"golang.org/x/sync/singleflight"

	"yoru/internal/anilist"
	"yoru/internal/library"
	"yoru/internal/metadata"
	"yoru/internal/store"
)

func (s *Server) random(w http.ResponseWriter, r *http.Request) {
	q := r.URL.Query()
	year, _ := strconv.Atoi(q.Get("year"))
	format := q.Get("format")
	genres := csv(q.Get("genres"))

	if len(genres) == 0 {
		ids, err := s.store.RandomIDs(r.Context(), format, year, 5)
		if err != nil {
			s.fail(w, "random", err)
			return
		}
		for _, id := range ids {
			if id <= 0 {
				continue
			}
			body, ok, _ := s.animeCard(r, id)
			if !ok {
				continue
			}
			if adult, err := s.store.IsAdult(r.Context(), id); err != nil || adult {
				continue
			}
			send(w, http.StatusOK, body)
			return
		}
	}

	m, err := s.anilist.Random(r.Context(), format, genres, year)
	if err != nil && !errors.Is(err, anilist.ErrNoMatch) {
		s.fail(w, "random", err)
		return
	}
	if err == nil {
		if body, ok, _ := s.animeCard(r, m.ID); ok {
			send(w, http.StatusOK, body)
			return
		}
	}
	send(w, http.StatusNotFound, map[string]any{"error": "No popular show matches these filters. Remove one and try again."})
}

const creditsWait = 15 * time.Second

func (s *Server) characters(w http.ResponseWriter, r *http.Request) {
	id, err := strconv.Atoi(r.PathValue("id"))
	if err != nil || id == 0 {
		send(w, http.StatusBadRequest, map[string]any{"error": "bad anime id"})
		return
	}
	if s.enricher == nil {
		send(w, http.StatusOK, map[string]any{"items": []any{}})
		return
	}

	ctx, cancel := context.WithTimeout(r.Context(), creditsWait)
	defer cancel()
	cast, err := s.enricher.Characters(ctx, id)
	if err != nil {
		s.log.Warn("characters", "anime", id, "err", err)
		send(w, http.StatusBadGateway, map[string]any{"error": "The cast couldn't be loaded. Try again."})
		return
	}
	send(w, http.StatusOK, map[string]any{"items": cast, "count": len(cast)})
}

func (s *Server) extra(w http.ResponseWriter, r *http.Request) {
	id, err := strconv.Atoi(r.PathValue("id"))
	if err != nil || id == 0 {
		send(w, http.StatusBadRequest, map[string]any{"error": "bad anime id"})
		return
	}
	if s.enricher == nil {
		send(w, http.StatusOK, metadata.Extra{})
		return
	}

	ctx, cancel := context.WithTimeout(r.Context(), creditsWait)
	defer cancel()
	out, err := s.enricher.Extra(ctx, id)
	if err != nil {
		s.log.Warn("anime extra", "anime", id, "err", err)
		send(w, http.StatusBadGateway, map[string]any{"error": "Music and staff couldn't be loaded. Try again."})
		return
	}
	send(w, http.StatusOK, out)
}

func (s *Server) anime(w http.ResponseWriter, r *http.Request) {
	id, err := strconv.Atoi(r.PathValue("id"))
	if err != nil || id == 0 {
		send(w, http.StatusBadRequest, map[string]any{"error": "bad anime id"})
		return
	}

	body, ok, down := s.animeCard(r, id)
	if down {
		send(w, http.StatusBadGateway, map[string]any{"error": "couldn't reach the catalogue; try again"})
		return
	}
	if !ok {
		send(w, http.StatusNotFound, map[string]any{"error": "anime not found"})
		return
	}

	if entry, err := s.store.ListEntry(r.Context(), id); err == nil && entry.AnimeID != 0 {
		body["listStatus"] = entry.Status
		body["progress"] = entry.Progress
		body["episodeCount"] = entry.Episodes
		body["repeat"] = entry.Repeat
		body["score"] = entry.Score
	}
	if art := s.savedArt(r.Context(), id); art != nil {
		body["art"] = art
	}
	if b, err := s.store.Bookmark(r.Context(), id); err == nil {
		body["bookmark"] = b
	}
	if f, err := s.store.FollowOf(r.Context(), id); err == nil {
		body["notify"] = f
	}

	if p, ok, err := s.store.LastInProgress(r.Context(), id); err == nil && ok {
		if episode, err := strconv.Atoi(p.EpKey); err == nil {
			body["resume"] = map[string]any{
				"episode": episode, "position": p.Position, "duration": p.Duration,
			}
		}
	}
	send(w, http.StatusOK, body)
}

const malWait = 8 * time.Second

func (s *Server) animeCard(r *http.Request, id int) (body map[string]any, ok, down bool) {
	titles := s.store.TitleMode(r.Context(), 0)

	entry, err := s.store.ListEntry(r.Context(), id)
	if err != nil {
		s.log.Warn("list progress", "err", err)
	}
	progress, listed := entry.Progress, entry.AnimeID != 0

	if malID := store.MALIDOf(id); malID > 0 {
		wait, cancel := context.WithTimeout(r.Context(), malWait)
		detail, err := s.enricher.Anime(wait, malID)
		cancel()
		if err == nil {
			var english *string
			if detail.English != "" {
				english = &detail.English
				if err := s.store.KeepEnglishTitle(r.Context(), id, detail.English); err != nil {
					s.log.Debug("keep the english title", "anime", id, "err", err)
				}
			}
			return withShowFacts(map[string]any{
				"id":       id,
				"malId":    malID,
				"source":   "myanimelist",
				"anime":    detail,
				"title":    store.PickTitle(titles, detail.Romaji, english),
				"onList":   listed,
				"progress": progress,
				"sync":     syncable(false, true),
			}, detail.Episodes, detail.Status, detail.Cover), true, false
		}

		s.log.Warn("myanimelist lookup failed, using corpus record", "mal", malID, "err", err)

		rec, recErr := s.store.CorpusRecord(r.Context(), id)
		if recErr != nil || rec.AnimeID == 0 {
			return nil, false, true
		}
		return corpusCard(rec, listed, progress), true, false
	}

	m, kept := anilist.Media{}, false
	if s.importer != nil {
		var (
			at    time.Time
			fresh bool
		)
		if m, at, fresh, kept = s.importer.Kept(r.Context(), id); kept && !fresh {
			s.refreshShow(r.Context(), id, at)
		}
	}
	if !kept {
		media, err := s.anilist.MediaByIDs(r.Context(), []int{id})
		failed := err != nil && (len(media) == 0 || !errors.Is(err, anilist.ErrIncomplete))
		if failed {
			if m, ok := s.savedAnime(r.Context(), id); ok {
				s.log.Warn("anilist unreachable, showing the saved record", "anime", id, "err", err)
				media, failed = []anilist.Media{m}, false
			}
		}
		if failed || len(media) == 0 {
			s.log.Warn("anime lookup failed", "anime", id, "returned", len(media), "err", err)
			if failed && s.onDisk(r.Context(), id) {
				if rec, err := s.store.CorpusRecord(r.Context(), id); err == nil && rec.AnimeID != 0 {
					return corpusCard(rec, listed, progress), true, false
				}
			}
			return nil, false, failed
		}
		m = media[0]

		if s.importer != nil {
			if _, err := s.importer.Save(r.Context(), media); err != nil {
				s.log.Warn("save anime", "anime", id, "err", err)
			}
		}
	}

	var romaji string
	if m.Title.Romaji != nil {
		romaji = *m.Title.Romaji
	}
	body = withShowFacts(map[string]any{
		"id":       id,
		"source":   "anilist",
		"anime":    m,
		"title":    store.PickTitle(titles, romaji, m.Title.English),
		"onList":   listed,
		"progress": progress,
		"sync":     syncable(true, m.IDMal != nil),
	}, episodesOf(m.Episodes), deref(m.Status), coverOf(m.CoverImage))
	if m.IDMal != nil {
		body["malId"] = *m.IDMal
	}
	if d, ok := s.store.ShowDelay(r.Context(), id); ok {
		body["delay"] = map[string]any{"episode": d.Episode, "wasAt": d.WasAt, "nowAt": d.NowAt}
	}
	if s.store.AiringDue(r.Context(), id) {
		body["airingDue"] = true
	}
	return body, true, false
}

func corpusCard(rec store.CorpusRecord, listed bool, progress int) map[string]any {
	body := map[string]any{
		"id":       rec.AnimeID,
		"source":   "corpus",
		"anime":    rec,
		"title":    rec.Primary,
		"partial":  true,
		"onList":   listed,
		"progress": progress,
		"sync":     syncable(rec.AnimeID > 0, rec.MalID > 0 || rec.AnimeID < 0),
	}
	if malID := max(rec.MalID, store.MALIDOf(rec.AnimeID)); malID > 0 {
		body["malId"] = malID
	}
	return withShowFacts(body, rec.Episodes, "", "")
}

func (s *Server) onDisk(ctx context.Context, id int) bool {
	files, err := s.store.LocalFiles(ctx, id, false, store.Paging{Page: 1, PerPage: 1})
	return err == nil && len(files.Items) > 0
}

func withShowFacts(body map[string]any, episodes int, status, cover string) map[string]any {
	if episodes > 0 {
		body["episodes"] = episodes
	}
	if status != "" {
		body["status"] = status
	}
	if cover != "" {
		body["cover"] = cover
	}
	return body
}

func episodesOf(n *int) int {
	if n == nil {
		return 0
	}
	return *n
}

func coverOf(c anilist.Cover) string {
	for _, url := range []*string{c.ExtraLarge, c.Large, c.Medium} {
		if url != nil && *url != "" {
			return *url
		}
	}
	return ""
}

const (
	showRefreshWait  = 2 * time.Minute
	showRefreshAgain = 10 * time.Minute
	showAiredAgain   = time.Minute
)

type showRefreshes struct {
	flight singleflight.Group
	mu     sync.Mutex
	missed map[int]missedRefresh
}

type missedRefresh struct {
	at     time.Time
	failed bool
}

func (r *showRefreshes) justMissed(id int, within time.Duration) (missed, failed bool) {
	r.mu.Lock()
	defer r.mu.Unlock()
	m := r.missed[id]
	missed = time.Since(m.at) < within
	return missed, missed && m.failed
}

func (r *showRefreshes) miss(id int, failed bool) {
	r.mu.Lock()
	defer r.mu.Unlock()
	if r.missed == nil || len(r.missed) > 500 {
		r.missed = map[int]missedRefresh{}
	}
	r.missed[id] = missedRefresh{time.Now(), failed}
}

func (r *showRefreshes) forgetFailed() {
	r.mu.Lock()
	defer r.mu.Unlock()
	maps.DeleteFunc(r.missed, func(_ int, m missedRefresh) bool { return m.failed })
}

func (s *Server) refreshShow(ctx context.Context, id int, at time.Time) {
	if s.anilist.Down() {
		anilist.NoteSaved(ctx, at)
		return
	}
	again := showRefreshAgain
	if s.store.AiringDue(ctx, id) {
		again = showAiredAgain
	}
	if missed, failed := s.showRefresh.justMissed(id, again); missed {
		if failed {
			anilist.NoteSaved(ctx, at)
		}
		return
	}
	anilist.NoteRefreshing(ctx)
	go s.showRefresh.flight.Do(strconv.Itoa(id), func() (any, error) {
		behind, cancel := context.WithTimeout(anilist.Fresh(anilist.Background(context.Background())), showRefreshWait)
		defer cancel()
		_, err := s.importer.Hydrate(behind, []int{id})
		if err != nil {
			s.log.Debug("refresh a saved show", "anime", id, "err", err)
		}
		if _, _, fresh, _ := s.importer.Kept(behind, id); (!fresh || s.store.AiringDue(behind, id)) && !s.anilist.Down() {
			s.showRefresh.miss(id, err != nil)
		}
		return nil, nil
	})
}

func (s *Server) savedAnime(ctx context.Context, id int) (anilist.Media, bool) {
	a, at, ok, err := s.store.AnimeRecord(ctx, id)
	if err != nil || !ok {
		return anilist.Media{}, false
	}
	anilist.NoteSaved(ctx, at)
	return library.FromRecord(a), true
}

func syncable(anilist, mal bool) map[string]bool {
	return map[string]bool{"anilist": anilist, "mal": mal}
}
