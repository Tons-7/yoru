package server

import (
	"context"
	"encoding/json"
	"errors"
	"maps"
	"net/http"
	"net/url"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"

	"yoru/internal/anilist"
	"yoru/internal/store"
)

func csv(v string) []string {
	if strings.TrimSpace(v) == "" {
		return nil
	}
	parts := strings.Split(v, ",")
	out := make([]string, 0, len(parts))
	for _, p := range parts {
		if p = strings.TrimSpace(p); p != "" {
			out = append(out, p)
		}
	}
	return out
}

func browseFilter(q url.Values) anilist.Browse {
	num := func(key string) int { n, _ := strconv.Atoi(q.Get(key)); return n }
	return anilist.Browse{
		Search:   q.Get("q"),
		Genres:   csv(q.Get("genres")),
		Tags:     csv(q.Get("tags")),
		Year:     num("year"),
		Season:   q.Get("season"),
		Formats:  csv(q.Get("formats")),
		Statuses: csv(q.Get("statuses")),
		Sort:     q.Get("sort"),
		Page:     num("page"),
		PerPage:  num("perPage"),

		WithAdult: q.Get("adult") == "true",
	}
}

func (s *Server) browse(w http.ResponseWriter, r *http.Request) {
	q := s.browseQuery(r)
	if studio, _ := strconv.Atoi(q.Get("studio")); studio > 0 {
		s.browseStudio(w, r, studio)
		return
	}

	filter := browseFilter(q)
	japaneseOrder := false
	if strings.EqualFold(filter.Sort, "title") && s.store.TitleMode(r.Context(), 0) == store.TitleEnglish {
		page, more, whole, err := s.byShownTitle(r.Context(), filter)
		if err != nil {
			s.fail(w, "browse by title", err)
			return
		}
		if whole {
			send(w, http.StatusOK, map[string]any{"items": s.decorate(r, page), "page": max(filter.Page, 1), "hasMore": more})
			return
		}
		japaneseOrder = true
	}
	result, err := s.anilist.BrowseMedia(r.Context(), filter)
	if err != nil {
		s.fail(w, "browse", err)
		return
	}
	if !result.HasNextPage && !anilist.UsedSaved(r.Context()) {
		s.countFromPage(r.Context(), countKey(q), filter, len(result.Media))
	}

	send(w, http.StatusOK, map[string]any{
		"items":         s.decorate(r, result.Media),
		"page":          max(filter.Page, 1),
		"hasMore":       result.HasNextPage,
		"japaneseOrder": japaneseOrder,
	})
}

func (s *Server) browseCount(w http.ResponseWriter, r *http.Request) {
	q := s.browseQuery(r)
	filter := browseFilter(q)

	n, err := s.countResults(r.Context(), countKey(q), filter)
	if errors.Is(err, anilist.ErrBusy) || anilist.Unreachable(r.Context(), err) {
		send(w, http.StatusServiceUnavailable, map[string]any{"error": err.Error(), "busy": true})
		return
	}
	if err != nil {
		s.fail(w, "browse count", err)
		return
	}
	send(w, http.StatusOK, map[string]any{"count": n, "capped": n >= anilist.BrowseCap})
}

func countKey(q url.Values) string {
	k := url.Values{}
	for _, name := range []string{"genres", "tags", "formats", "statuses"} {
		if list := csv(q.Get(name)); len(list) > 0 {
			slices.Sort(list)
			k[name] = list
		}
	}
	for _, name := range []string{"q", "year", "season", "adult"} {
		if v := strings.TrimSpace(q.Get(name)); v != "" {
			k.Set(name, v)
		}
	}
	return "browse-count?" + k.Encode()
}

const (
	countFresh = 6 * time.Hour
	countHeld  = 10 * time.Minute
)

type browseCounts struct {
	mu      sync.Mutex
	begun   map[string]begunCount
	running map[string]chan struct{}
}

type begunCount struct {
	search *anilist.Counting
	at     time.Time
}

func (c *browseCounts) hold(ctx context.Context, key string) (release func(), err error) {
	for {
		c.mu.Lock()
		wait, busy := c.running[key]
		if !busy {
			if c.running == nil {
				c.running = map[string]chan struct{}{}
			}
			mine := make(chan struct{})
			c.running[key] = mine
			c.mu.Unlock()
			return func() {
				c.mu.Lock()
				delete(c.running, key)
				c.mu.Unlock()
				close(mine)
			}, nil
		}
		c.mu.Unlock()
		select {
		case <-wait:
		case <-ctx.Done():
			return nil, ctx.Err()
		}
	}
}

func (c *browseCounts) unfinished(key string) *anilist.Counting {
	c.mu.Lock()
	defer c.mu.Unlock()
	maps.DeleteFunc(c.begun, func(_ string, b begunCount) bool { return time.Since(b.at) > countHeld })
	return c.begun[key].search
}

func (c *browseCounts) begin(key string, last int) *anilist.Counting {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.begun == nil {
		c.begun = map[string]begunCount{}
	}
	search := anilist.CountFrom(last)
	c.begun[key] = begunCount{search: search, at: time.Now()}
	return search
}

func (c *browseCounts) finish(key string) {
	c.mu.Lock()
	delete(c.begun, key)
	c.mu.Unlock()
}

func (s *Server) countResults(ctx context.Context, key string, b anilist.Browse) (int, error) {
	release, err := s.counts.hold(ctx, key)
	if err != nil {
		return 0, err
	}
	defer release()

	known := 1
	if b.Page > 0 {
		known = b.Page*perPageOf(b.PerPage) + 1
	}
	search := s.counts.unfinished(key)
	if search == nil {
		last, at := s.lastCount(ctx, key)
		age := time.Since(at)
		if age > -time.Minute && age < countFresh && (known <= last || last >= anilist.BrowseCap) {
			return last, nil
		}
		search = s.counts.begin(key, last)
	}
	n, err := s.anilist.BrowseCount(ctx, b, search, known)
	if err != nil {
		return 0, err
	}
	s.keepCount(ctx, key, n)
	return n, nil
}

func (s *Server) lastCount(ctx context.Context, key string) (n int, at time.Time) {
	body, at, ok := s.store.LoadAnswer(ctx, key)
	if !ok || json.Unmarshal(body, &n) != nil {
		return 0, time.Time{}
	}
	return n, at
}

func (s *Server) keepCount(ctx context.Context, key string, n int) {
	s.counts.finish(key)
	if err := s.store.SaveAnswer(context.WithoutCancel(ctx), key, []byte(strconv.Itoa(n))); err != nil {
		s.log.Warn("keep a browse count", "err", err)
	}
}

func (s *Server) countFromPage(ctx context.Context, key string, b anilist.Browse, items int) {
	before := (max(b.Page, 1) - 1) * perPageOf(b.PerPage)
	last, at := s.lastCount(ctx, key)
	n := min(before+items, anilist.BrowseCap)
	switch {
	case items == 0 && last > before:
		s.counts.begin(key, before)
	case items == 0 || before == 0 && at.IsZero():
	case n != last || time.Since(at) >= countFresh:
		s.keepCount(ctx, key, n)
	}
}

func (s *Server) studios(w http.ResponseWriter, r *http.Request) {
	search := strings.TrimSpace(r.URL.Query().Get("q"))
	if len(search) < 2 {
		send(w, http.StatusOK, map[string]any{"studios": []anilist.Studio{}})
		return
	}
	found, err := s.anilist.SearchStudios(r.Context(), search)
	if err != nil {
		s.fail(w, "studios", err)
		return
	}
	send(w, http.StatusOK, map[string]any{"studios": found})
}

func containsFold(list []string, v string) bool {
	return slices.ContainsFunc(list, func(x string) bool { return strings.EqualFold(x, v) })
}

func deref(s *string) string {
	if s == nil {
		return ""
	}
	return *s
}

func hasAll(have, want []string) bool {
	for _, w := range want {
		if !containsFold(have, w) {
			return false
		}
	}
	return true
}

func (s *Server) remember(r *http.Request, media []anilist.Media) {
	if s.importer != nil {
		s.importer.Remember(r.Context(), media)
	}
}

func (s *Server) decorate(r *http.Request, media []anilist.Media) []discoverItem {
	s.remember(r, media)
	return s.decorateOnly(r, media)
}

func (s *Server) decorateOnly(r *http.Request, media []anilist.Media) []discoverItem {
	onList, err := s.store.ListEntries(r.Context())
	if err != nil {
		s.log.Warn("list entries", "err", err)
	}
	titles := s.store.TitleMode(r.Context(), 0)
	var soon []int
	for _, m := range media {
		if m.Status != nil && *m.Status == "NOT_YET_RELEASED" {
			soon = append(soon, m.ID)
		}
	}
	alerts, err := s.store.FollowsOf(r.Context(), soon)
	if err != nil {
		s.log.Warn("follows", "err", err)
	}
	liked, err := s.store.Favourites(r.Context())
	if err != nil {
		s.log.Warn("favourites", "err", err)
	}

	keys := s.keyArts(r.Context(), media)
	items := make([]discoverItem, 0, len(media))
	for _, m := range media {
		entry, listed := onList[m.ID]

		it := discoverItem{
			ID:          m.ID,
			English:     m.Title.English,
			Cover:       m.CoverImage.Large,
			CoverLarge:  m.CoverImage.ExtraLarge,
			Thumb:       m.CoverImage.Medium,
			Banner:      m.BannerImage,
			Color:       m.CoverImage.Color,
			Format:      m.Format,
			Status:      m.Status,
			Episodes:    m.Episodes,
			Season:      m.Season,
			SeasonYear:  m.SeasonYear,
			Score:       m.AverageScore,
			Popularity:  m.Popularity,
			Genres:      m.Genres,
			MalID:       m.IDMal,
			StartDate:   isoDate(m.StartDate),
			EndDate:     isoDate(m.EndDate),
			Duration:    m.Duration,
			Description: m.Description,
			OnList:      listed,
			Progress:    entry.Progress,
			Art:         s.artOf(m, keys[m.ID]),
		}
		if listed && entry.Status != "" {
			status := entry.Status
			it.ListStatus = &status
		}
		if m.Title.Romaji != nil {
			it.Romaji = *m.Title.Romaji
		}
		if m.Status != nil && *m.Status == "NOT_YET_RELEASED" && alerts != nil {
			on := alerts[m.ID]
			it.AlertOn = &on
		}
		if liked != nil {
			on := liked[m.ID]
			it.Favourite = &on
		}
		if m.NextAiring != nil {
			it.NextEpisode, it.NextAiringAt = m.NextAiring.Episode, int64(m.NextAiring.AiringAt)
		}
		for _, n := range m.Studios.Nodes {
			it.Studios = append(it.Studios, anilist.Studio{ID: n.ID, Name: n.Name})
		}
		it.Title = store.PickTitle(titles, it.Romaji, it.English)
		items = append(items, it)
	}
	return items
}

func (s *Server) recommend(w http.ResponseWriter, r *http.Request) {
	animeID, _ := strconv.Atoi(r.URL.Query().Get("anime"))
	if animeID <= 0 {
		send(w, http.StatusBadRequest, map[string]any{"error": "anime is required"})
		return
	}
	limit, _ := strconv.Atoi(r.URL.Query().Get("limit"))

	rec, err := s.anilist.Recommend(r.Context(), animeID, limit)
	if err != nil {
		s.fail(w, "recommend", err)
		return
	}

	adult, _ := s.store.IsAdult(r.Context(), animeID)
	adult = adult || s.adultPicks(r.Context())
	listed, err := s.store.ListProgress(r.Context())
	if err != nil {
		s.log.Warn("list progress", "err", err)
	}
	media := make([]anilist.Media, 0, len(rec.Items))
	for _, item := range rec.Items {
		if _, mine := listed[item.Media.ID]; item.Media.IsAdult && !mine && !adult {
			continue
		}
		media = append(media, item.Media)
	}
	source := "community"

	if len(media) == 0 && len(rec.Genres) > 0 {
		source = "genre"
		fallback, err := s.anilist.BrowseMedia(r.Context(), anilist.Browse{
			Genres: rec.Genres, Sort: "popular", PerPage: 20,
		})
		if err != nil {
			s.fail(w, "recommend fallback", err)
			return
		}
		for _, m := range fallback.Media {
			if m.ID != animeID {
				media = append(media, m)
			}
		}
	}

	send(w, http.StatusOK, map[string]any{
		"items":  s.decorate(r, media),
		"source": source,
		"genres": rec.Genres,
	})
}

type vocabulary struct {
	mu      sync.Mutex
	genres  []string
	tags    []anilist.TagOption
	fetched time.Time
}

func (s *Server) filters(w http.ResponseWriter, r *http.Request) {
	s.vocab.mu.Lock()
	stale := time.Since(s.vocab.fetched) > 24*time.Hour || len(s.vocab.genres) == 0
	genres, tags := s.vocab.genres, s.vocab.tags
	s.vocab.mu.Unlock()

	partial := false
	if stale {
		fresh, freshTags, err := s.anilist.Vocabulary(r.Context())
		if err != nil {
			if len(genres) == 0 {
				s.log.Warn("genres and tags", "err", err)
				genres, tags, partial = []string{}, []anilist.TagOption{}, true
			}
		} else {
			genres, tags = fresh, freshTags

			if !anilist.UsedSaved(r.Context()) {
				s.vocab.mu.Lock()
				s.vocab.genres, s.vocab.tags, s.vocab.fetched = fresh, freshTags, time.Now()
				s.vocab.mu.Unlock()
			}
		}
	}

	season, year := anilist.Season(time.Now())
	years := make([]int, 0, year-1938)
	for y := year + 1; y >= 1940; y-- {
		years = append(years, y)
	}

	send(w, http.StatusOK, map[string]any{
		"genres":   genres,
		"tags":     tags,
		"formats":  anilist.Formats,
		"statuses": anilist.Statuses,
		"seasons":  anilist.Seasons,
		"sorts":    anilist.BrowseSorts(),
		"years":    years,
		"current":  map[string]any{"season": season, "year": year},
		"partial":  partial,
	})
}
