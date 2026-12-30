package server

import (
	"cmp"
	"context"
	"encoding/json"
	"maps"
	"net/http"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"

	"yoru/internal/bt/metainfo"
	"yoru/internal/indexer"
	"yoru/internal/library"
	"yoru/internal/match"
	"yoru/internal/score"
	"yoru/internal/store"
)

type indexHolder struct {
	mu sync.RWMutex
	ix *match.Index

	building sync.Mutex
}

func (h *indexHolder) get() *match.Index {
	h.mu.RLock()
	defer h.mu.RUnlock()
	return h.ix
}

func (h *indexHolder) set(ix *match.Index) {
	h.mu.Lock()
	h.ix = ix
	h.mu.Unlock()
}

func (s *Server) corpusStats(w http.ResponseWriter, r *http.Request) {
	stats, err := s.store.CorpusStats(r.Context())
	if err != nil {
		s.fail(w, "corpus stats", err)
		return
	}

	indexed := 0
	if ix := s.index.get(); ix != nil {
		indexed = ix.Len()
	}
	dates, err := s.store.SourceDates(r.Context())
	if err != nil {
		s.log.Warn("source dates", "err", err)
	}
	send(w, http.StatusOK, map[string]any{
		"anime": stats.Anime, "titles": stats.Titles,
		"dead": stats.Dead, "indexed": indexed, "newData": dates,
	})
}

func (s *Server) episodes(w http.ResponseWriter, r *http.Request) {
	id, _ := strconv.Atoi(r.URL.Query().Get("id"))
	if id == 0 {
		send(w, http.StatusBadRequest, map[string]any{"error": "id is required"})
		return
	}

	titlesPending := false
	if s.enricher != nil {
		refreshing := s.enricher.Episodes(r.Context(), id)
		titlesPending = s.enricher.TitlesPending(r.Context(), id) || refreshing
	}

	airingDue := s.importer != nil && s.store.AiringDue(r.Context(), id)
	if s.importer != nil {
		if _, at, fresh, kept := s.importer.Kept(r.Context(), id); airingDue || kept && !fresh {
			s.refreshShow(r.Context(), id, at)
		}
	}

	eps, err := s.store.Episodes(r.Context(), id)
	if err != nil {
		s.fail(w, "episodes", err)
		return
	}
	if trimmed, err := s.store.TrimPastTheCount(r.Context(), id, eps); err != nil {
		s.log.Warn("trim episodes past the count", "anime", id, "err", err)
	} else if trimmed {
		if eps, err = s.store.Episodes(r.Context(), id); err != nil {
			s.fail(w, "episodes", err)
			return
		}
	}

	if len(eps) == 0 && s.importer != nil {
		if _, err := s.importer.Hydrate(r.Context(), []int{id}); err != nil {
			s.log.Warn("hydrate anime", "anime", id, "err", err)
		} else if eps, err = s.store.Episodes(r.Context(), id); err != nil {
			s.fail(w, "episodes", err)
			return
		}
	}

	planned := slices.ContainsFunc(eps, func(e store.EpisodeRow) bool { return e.Planned })
	if len(eps) > 0 && (eps[0].Planned || planned && s.store.EpisodesBare(r.Context(), id) || !s.store.Finished(r.Context(), id) && s.store.EpisodesFromReleasesOnly(r.Context(), id)) {
		s.deriveEpisodesAsync(id)
	}
	s.markFound(r.Context(), id, eps)
	if err := s.markStates(r.Context(), id, eps); err != nil {
		s.fail(w, "episode states", err)
		return
	}

	send(w, http.StatusOK, map[string]any{"items": eps, "count": len(eps), "titlesPending": titlesPending, "airingDue": airingDue,
		"derivePending": s.derivingNow(id)})
}

func (s *Server) markFound(ctx context.Context, animeID int, eps []store.EpisodeRow) {
	var cover library.Coverage
	if s.watcher != nil && !s.store.Finished(ctx, animeID) {
		cover = s.watcher.Coverage(ctx)[animeID]
	}
	if cover.Latest == 0 && !slices.ContainsFunc(eps, func(e store.EpisodeRow) bool { return e.Planned }) {
		return
	}
	ready, err := s.store.ReadyEpisodes(ctx, []int{animeID})
	if err != nil {
		return
	}
	now := time.Now().Unix()
	for i := range eps {
		e := &eps[i]
		found := ready[[2]int{animeID, e.Number}]
		e.Found = e.Planned && found
		if found || e.Watched || e.OnDisk || e.Local || e.AirDate == nil || *e.AirDate > now || !s.watcher.LooksFor(ctx, animeID, e.Number, cover) {
			continue
		}
		e.Missing = true
		if at, ok := s.watcher.CheckedAt(animeID, e.Number); ok {
			e.CheckedAt = at.Unix()
		}
	}
}

func (s *Server) derivingNow(animeID int) bool {
	s.derivingMu.Lock()
	defer s.derivingMu.Unlock()
	_, busy := s.deriving[animeID]
	return busy
}

const deriveRetry = 10 * time.Minute

func (s *Server) deriveEpisodesAsync(animeID int) {
	if s.finder == nil || s.store.EpisodesDerived(context.Background(), animeID) {
		return
	}

	s.derivingMu.Lock()
	if _, busy := s.deriving[animeID]; busy || time.Since(s.deriveFailed[animeID]) < deriveRetry {
		s.derivingMu.Unlock()
		return
	}
	s.deriving[animeID] = struct{}{}
	s.derivingMu.Unlock()

	go func() {
		defer func() {
			s.derivingMu.Lock()
			delete(s.deriving, animeID)
			s.derivingMu.Unlock()
		}()

		ctx, cancel := detached(5 * time.Minute)
		defer cancel()

		failed := func(what string, err error) {
			s.log.Warn(what, "anime", animeID, "err", err)
			s.derivingMu.Lock()
			if s.deriveFailed == nil {
				s.deriveFailed = map[int]time.Time{}
			}
			maps.DeleteFunc(s.deriveFailed, func(_ int, at time.Time) bool { return time.Since(at) >= deriveRetry })
			s.deriveFailed[animeID] = time.Now()
			s.derivingMu.Unlock()
		}
		numbers, err := s.finder.EpisodeNumbers(ctx, animeID)
		if err != nil {
			failed("derive episodes", err)
			return
		}
		saved, err := s.store.SaveDerivedEpisodes(ctx, animeID, numbers)
		if err != nil {
			failed("save derived episodes", err)
			return
		}
		if saved > 0 {
			s.log.Info("episodes derived from releases", "anime", animeID, "count", saved)
		}
	}()
}

func (s *Server) cleanOrphans(w http.ResponseWriter, r *http.Request) {
	if s.cache == nil {
		send(w, http.StatusServiceUnavailable, map[string]any{"error": "torrent engine unavailable"})
		return
	}

	var body struct {
		Names []string `json:"names"`
	}
	var files []library.Orphan
	var err error
	switch {
	case r.Method == http.MethodGet:
		files, err = s.cache.Orphans(r.Context(), true)
	case r.ContentLength != 0:
		if err := json.NewDecoder(http.MaxBytesReader(w, r.Body, 8<<20)).Decode(&body); err != nil {
			send(w, http.StatusBadRequest, map[string]any{"error": "invalid request body"})
			return
		}
		files, err = s.cache.RemoveOrphans(r.Context(), body.Names)
	default:
		send(w, http.StatusBadRequest, map[string]any{"error": "names to delete are required"})
		return
	}
	if err != nil {
		s.fail(w, "clean orphans", err)
		return
	}
	var bytes int64
	removed := map[string]bool{}
	for _, f := range files {
		bytes += f.Bytes
		removed[f.Name] = true
	}
	kept := []string{}
	for _, n := range body.Names {
		if !removed[n] {
			kept = append(kept, n)
		}
	}
	send(w, http.StatusOK, map[string]any{"files": files, "removed": len(files), "freedBytes": bytes, "kept": kept})
}

func (s *Server) seasonCount(w http.ResponseWriter, r *http.Request) {
	id, _ := strconv.Atoi(r.URL.Query().Get("id"))
	if id == 0 {
		send(w, http.StatusBadRequest, map[string]any{"error": "id is required"})
		return
	}
	if s.relations == nil {
		send(w, http.StatusOK, map[string]any{"season": 0, "total": 0})
		return
	}
	season, total, err := s.relations.Seasons(r.Context(), id)
	if err != nil {
		if r.Context().Err() == nil {
			s.log.Warn("count seasons", "anime", id, "err", err)
		}
		send(w, http.StatusServiceUnavailable, map[string]any{"error": "the seasons aren't known yet"})
		return
	}
	send(w, http.StatusOK, map[string]any{"season": season, "total": total})
}

func (s *Server) franchise(w http.ResponseWriter, r *http.Request) {
	id, _ := strconv.Atoi(r.URL.Query().Get("id"))
	if id == 0 {
		send(w, http.StatusBadRequest, map[string]any{"error": "id is required"})
		return
	}

	unknown, incomplete := false, false
	if s.relations != nil {
		if err := s.relations.Ensure(r.Context(), id); err != nil {
			s.log.Warn("fetch relations", "anime", id, "err", err)
			unknown = !s.store.RelationsFetched(r.Context(), id)
		}
	}

	fr, err := s.store.Franchise(r.Context(), id)
	if err != nil {
		s.fail(w, "franchise", err)
		return
	}

	var missing []int
	for _, season := range fr.Seasons {
		if season.Romaji == "" {
			missing = append(missing, season.ID)
		}
	}
	if len(missing) > 0 && s.importer != nil {
		if _, err := s.importer.Hydrate(r.Context(), missing); err != nil {
			s.log.Warn("hydrate franchise", "anime", id, "err", err)
			incomplete = true
		} else if fr, err = s.store.Franchise(r.Context(), id); err != nil {
			s.fail(w, "franchise", err)
			return
		}
	}

	related, err := s.store.RelatedToShow(r.Context(), id)
	if err != nil {
		s.log.Warn("related entries", "anime", id, "err", err)
	}
	var blank []int
	for _, e := range related {
		if e.Romaji == "" {
			blank = append(blank, e.ID)
		}
	}
	if len(blank) > 0 && s.importer != nil {
		if _, err := s.importer.Hydrate(r.Context(), blank); err != nil {
			s.log.Warn("hydrate related", "anime", id, "err", err)
			incomplete = true
		} else if related, err = s.store.RelatedToShow(r.Context(), id); err != nil {
			s.fail(w, "related entries", err)
			return
		}
	}

	if unknown && len(fr.Seasons) < 2 && len(related) == 0 {
		send(w, http.StatusServiceUnavailable, map[string]any{"error": "The seasons couldn't be loaded. Try again."})
		return
	}

	ids := make([]int, len(fr.Seasons))
	for i, season := range fr.Seasons {
		ids[i] = season.ID
	}
	alerts, err := s.store.FollowsOf(r.Context(), ids)
	if err != nil {
		s.log.Warn("alerts of the seasons", "anime", id, "err", err)
	}
	titles := s.store.TitleMode(r.Context(), 0)
	for i := range fr.Seasons {
		fr.Seasons[i].Alerts = alerts[fr.Seasons[i].ID]
		fr.Seasons[i].Title = store.PickTitle(titles, fr.Seasons[i].Romaji, fr.Seasons[i].English)
	}
	for i := range related {
		related[i].Title = store.PickTitle(titles, related[i].Romaji, related[i].English)
	}
	send(w, http.StatusOK, map[string]any{
		"rootId":     fr.RootID,
		"seasons":    fr.Seasons,
		"related":    related,
		"incomplete": unknown || incomplete,
	})
}

func (s *Server) episodeSources(w http.ResponseWriter, r *http.Request) {
	if s.finder == nil {
		send(w, http.StatusServiceUnavailable, map[string]any{
			"error": "release search unavailable",
		})
		return
	}

	id, _ := strconv.Atoi(r.URL.Query().Get("id"))
	episode, _ := strconv.Atoi(r.URL.Query().Get("episode"))
	if id == 0 {
		send(w, http.StatusBadRequest, map[string]any{"error": "id is required"})
		return
	}

	if id > 0 {
		s.hydrate(r.Context(), []int{id})
	}

	season, _ := strconv.Atoi(r.URL.Query().Get("season"))
	prefs := s.preferences(r.Context(), id)
	switch a := r.URL.Query().Get("audio"); a {
	case "sub", "dub", "either":
		prefs.Audio = a
	}

	if m := strings.TrimSpace(r.URL.Query().Get("magnet")); m != "" && r.Method == http.MethodPost {
		magnet, err := metainfo.ParseMagnetUri(m)
		if err != nil {
			s.log.Warn("read a pasted magnet link", "err", err)
			send(w, http.StatusBadRequest, map[string]any{"error": "Yoru can't read that magnet link. Copy the whole link and paste it again, or choose another release."})
			return
		}
		s.finder.Ask(id, episode, "", &indexer.Torrent{
			Title:    cmp.Or(magnet.DisplayName, "Pasted magnet "+magnet.InfoHash.HexString()[:8]),
			InfoHash: magnet.InfoHash.HexString(),
			Trackers: magnet.Trackers,
			Indexer:  library.Pasted,
		})
	}
	if q := r.URL.Query().Get("q"); q != "" && r.Method == http.MethodPost {
		s.finder.Ask(id, episode, q, nil)
	}

	got, err := s.finder.Find(r.Context(), library.Request{
		AnimeID: id,
		Episode: episode,
		Season:  season,
		Prefs:   prefs,
		Raws:    true,
	})
	if err != nil {
		s.fail(w, "episode sources", err)
		return
	}
	send(w, http.StatusOK, got)
}

func (s *Server) preferences(ctx context.Context, animeID int) score.Preferences {
	resolved, err := s.store.Prefs(ctx, animeID)
	if err != nil {
		s.log.Warn("read preferences", "anime", animeID, "err", err)
		return score.DefaultPreferences()
	}
	return library.Preferences(resolved)
}

func (s *Server) noFolders(ctx context.Context) bool {
	if s.scanner == nil {
		return true
	}
	roots, err := s.scanner.Roots(ctx)
	return err == nil && len(roots) == 0
}

func (s *Server) scanIndex(ctx context.Context) (*match.Index, error) {
	s.index.building.Lock()
	defer s.index.building.Unlock()
	if s.noFolders(ctx) {
		s.index.set(nil)
		return match.NewIndex(), nil
	}
	if ix := s.index.get(); ix != nil {
		return ix, nil
	}
	ix, err := s.store.BuildIndex(ctx)
	if err == nil {
		s.index.set(ix)
	}
	return ix, err
}

func (s *Server) RebuildIndex(ctx context.Context) error {
	s.index.building.Lock()
	defer s.index.building.Unlock()
	if s.noFolders(ctx) {
		s.index.set(nil)
		return nil
	}
	ix, err := s.store.BuildIndex(ctx)
	if err != nil {
		return err
	}
	was := s.index.get()
	s.index.set(ix)
	s.log.Info("match index built", "anime", ix.Len())
	if was != nil && was.Len() == 0 && ix.Len() > 0 {
		s.scanSoon()
	}
	return nil
}
