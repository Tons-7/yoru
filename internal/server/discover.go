package server

import (
	"context"
	"crypto/tls"
	"errors"
	"fmt"
	"net"
	"net/http"
	"slices"
	"strconv"
	"sync"
	"time"

	"golang.org/x/sync/singleflight"

	"yoru/internal/anilist"
	"yoru/internal/store"
)

type discoverItem struct {
	ID      int     `json:"id"`
	Title   string  `json:"title"`
	Romaji  string  `json:"romaji"`
	English *string `json:"english,omitempty"`

	Cover      *string `json:"cover,omitempty"`
	CoverLarge *string `json:"coverLarge,omitempty"`
	Thumb      *string `json:"thumb,omitempty"`
	Banner     *string `json:"banner,omitempty"`
	Color      *string `json:"color,omitempty"`
	Format     *string `json:"format,omitempty"`
	Status     *string `json:"status,omitempty"`
	Episodes   *int    `json:"episodes,omitempty"`
	Season     *string `json:"season,omitempty"`
	SeasonYear *int    `json:"seasonYear,omitempty"`
	Score      *int    `json:"score,omitempty"`
	Popularity *int    `json:"popularity,omitempty"`
	Genres     []string

	Description *string `json:"description,omitempty"`
	OnList      bool    `json:"onList"`
	Progress    int     `json:"progress"`

	ListStatus *string `json:"listStatus,omitempty"`
	AlertOn    *bool   `json:"alertOn,omitempty"`
	Favourite  *bool   `json:"favourite,omitempty"`

	MalID        *int             `json:"malId,omitempty"`
	NextEpisode  int              `json:"nextEpisode,omitempty"`
	NextAiringAt int64            `json:"nextAiringAt,omitempty"`
	StartDate    string           `json:"startDate,omitempty"`
	EndDate      string           `json:"endDate,omitempty"`
	Duration     *int             `json:"duration,omitempty"`
	Studios      []anilist.Studio `json:"studios,omitempty"`

	Art *store.Art `json:"art,omitempty"`
}

func isoDate(d anilist.FuzzyDate) string {
	switch {
	case d.Year == nil:
		return ""
	case d.Month == nil:
		return strconv.Itoa(*d.Year)
	case d.Day == nil:
		return fmt.Sprintf("%04d-%02d", *d.Year, *d.Month)
	}
	return fmt.Sprintf("%04d-%02d-%02d", *d.Year, *d.Month, *d.Day)
}

func (s *Server) WarmRankings(ctx context.Context) {
	for {
		wait := risingTTL
		for _, sort := range []string{anilist.SortWeek, anilist.SortMonth} {
			days, _ := anilist.RisingWindow(sort)
			_, _, err := s.rising.compute("warm "+sort, func() (anilist.DiscoverPage, bool, error) {
				result, err := s.anilist.Rising(ctx, days, 30)
				if err == nil {
					s.rising.put(sort, result)
				}
				return result, false, err
			})
			if err != nil {
				if ctx.Err() != nil {
					return
				}
				s.log.Warn("warm ranking", "sort", sort, "err", err)
				wait = warmRetry
			}
		}

		select {
		case <-ctx.Done():
			return
		case <-time.After(wait):
		}
	}
}

var warmRetry = 5 * time.Minute

func (s *Server) ranked(r *http.Request, sort string, page, perPage int) (anilist.DiscoverPage, bool, error) {
	days, computed := anilist.RisingWindow(sort)
	if !computed {
		result, err := s.anilist.Discover(r.Context(), sort, page, perPage)
		return result, false, err
	}

	if hit, ok := s.rising.get(sort); ok {
		return hit, true, nil
	}
	result, saved, err := s.rising.compute(sort, func() (anilist.DiscoverPage, bool, error) {
		ctx, cancel := context.WithTimeout(context.WithoutCancel(r.Context()), 2*time.Minute)
		defer cancel()
		result, err := s.anilist.Rising(ctx, days, max(perPage, 30))
		saved := anilist.UsedSaved(ctx)
		if err == nil && !saved {
			s.rising.put(sort, result)
		}
		return result, saved, err
	})
	if saved && !anilist.UsedSaved(r.Context()) {
		anilist.NoteRefreshing(r.Context())
	}
	return result, false, err
}

type risingCache struct {
	mu     sync.Mutex
	page   map[string]risingEntry
	flight singleflight.Group
}

func (c *risingCache) compute(key string, fetch func() (anilist.DiscoverPage, bool, error)) (anilist.DiscoverPage, bool, error) {
	type answer struct {
		page  anilist.DiscoverPage
		saved bool
	}
	v, err, _ := c.flight.Do(key, func() (any, error) {
		page, saved, err := fetch()
		return answer{page, saved}, err
	})
	if err != nil {
		return anilist.DiscoverPage{}, false, err
	}
	a := v.(answer)
	return a.page, a.saved, nil
}

type risingEntry struct {
	result anilist.DiscoverPage
	at     time.Time
}

const risingTTL = 3 * time.Hour

func (c *risingCache) get(key string) (anilist.DiscoverPage, bool) {
	c.mu.Lock()
	defer c.mu.Unlock()

	e, ok := c.page[key]
	if !ok || time.Since(e.at) > risingTTL+10*time.Minute {
		return anilist.DiscoverPage{}, false
	}
	return e.result, true
}

func (c *risingCache) put(key string, result anilist.DiscoverPage) {
	c.mu.Lock()
	defer c.mu.Unlock()

	if c.page == nil {
		c.page = map[string]risingEntry{}
	}
	c.page[key] = risingEntry{result: result, at: time.Now()}
}

func (s *Server) discover(w http.ResponseWriter, r *http.Request) {
	q := r.URL.Query()

	sort := q.Get("sort")
	if sort == "" {
		sort = anilist.SortTrending
	}
	page, _ := strconv.Atoi(q.Get("page"))
	perPage, _ := strconv.Atoi(q.Get("perPage"))

	if !slices.Contains(anilist.Sorts(), sort) {
		send(w, http.StatusBadRequest, map[string]any{"error": "unknown sort " + sort, "sorts": anilist.Sorts()})
		return
	}
	result, cached, err := s.ranked(r, sort, page, perPage)
	if err != nil {
		s.fail(w, "discover", err)
		return
	}

	var items []discoverItem
	if cached {
		items = s.decorateOnly(r, result.Media)
	} else {
		items = s.decorate(r, result.Media)
	}

	if page <= 0 {
		page = 1
	}
	season, year := anilist.Season(time.Now())

	send(w, http.StatusOK, map[string]any{
		"items":   items,
		"sort":    sort,
		"page":    page,
		"hasMore": result.HasNextPage,
		"sorts":   anilist.Sorts(),
		"season":  map[string]any{"season": season, "year": year},
	})
}

func (s *Server) anilistRecheck(w http.ResponseWriter, r *http.Request) {
	if err := s.anilist.Recheck(r.Context()); err != nil {
		send(w, http.StatusOK, map[string]any{"live": false, "error": err.Error(), "cause": networkCause(err)})
		return
	}
	s.showRefresh.forgetFailed()
	send(w, http.StatusOK, map[string]any{"live": true})
}

func networkCause(err error) string {
	if _, ok := errors.AsType[*tls.CertificateVerificationError](err); ok {
		return "certificate"
	}
	if _, ok := errors.AsType[*net.DNSError](err); ok {
		return "dns"
	}
	return ""
}
