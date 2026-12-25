package server

import (
	"context"
	"net/http"
	"slices"
	"strings"
	"sync"
	"time"

	"golang.org/x/text/unicode/norm"

	"yoru/internal/anilist"
	"yoru/internal/store"
)

type studioLists struct {
	mu      sync.Mutex
	done    map[int]studioList
	running map[int]chan struct{}

	first map[int]firstPage
}

type firstPage struct {
	sort string
	ids  []int
}

func (c *studioLists) servedFirst(id int, sort string, shown []anilist.Media) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.first == nil || len(c.first) > 10*studioKeep {
		c.first = map[int]firstPage{}
	}
	ids := make([]int, len(shown))
	for i, m := range shown {
		ids[i] = m.ID
	}
	c.first[id] = firstPage{sort: sort, ids: ids}
}

func (c *studioLists) firstShown(id int, sort string) []int {
	c.mu.Lock()
	defer c.mu.Unlock()
	if f, ok := c.first[id]; ok && f.sort == sort {
		return f.ids
	}
	return nil
}

type studioList struct {
	name  string
	works []anilist.Media
	at    time.Time
}

const (
	studioTTL  = 6 * time.Hour
	studioKeep = 8
)

func (c *studioLists) get(ctx context.Context, id int, fetch func() (string, []anilist.Media, error)) (studioList, error) {
	for {
		c.mu.Lock()
		if l, ok := c.done[id]; ok && time.Since(l.at) < studioTTL {
			c.mu.Unlock()
			return l, nil
		}
		wait, busy := c.running[id]
		if !busy {
			if c.running == nil {
				c.running, c.done = map[int]chan struct{}{}, map[int]studioList{}
			}
			wait = make(chan struct{})
			c.running[id] = wait
		}
		c.mu.Unlock()
		if busy {
			select {
			case <-wait:
				continue
			case <-ctx.Done():
				return studioList{}, ctx.Err()
			}
		}

		name, works, err := fetch()
		l := studioList{name: name, works: works, at: time.Now()}
		c.mu.Lock()
		delete(c.running, id)
		if err == nil && !anilist.UsedSaved(ctx) {
			c.done[id] = l
			c.evict()
		}
		c.mu.Unlock()
		close(wait)
		return l, err
	}
}

func (c *studioLists) have(id int) bool {
	c.mu.Lock()
	defer c.mu.Unlock()
	l, ok := c.done[id]
	return ok && time.Since(l.at) < studioTTL
}

func (c *studioLists) evict() {
	for len(c.done) > studioKeep {
		oldest, at := 0, time.Time{}
		for id, l := range c.done {
			if at.IsZero() || l.at.Before(at) {
				oldest, at = id, l.at
			}
		}
		delete(c.done, oldest)
	}
}

func (s *Server) browseStudio(w http.ResponseWriter, r *http.Request, studio int) {
	b := browseFilter(s.browseQuery(r))
	page, perPage := max(b.Page, 1), perPageOf(b.PerPage)

	titles := s.store.TitleMode(r.Context(), 0)
	byShown := strings.EqualFold(b.Sort, "title") && titles == store.TitleEnglish
	if page == 1 && !narrows(b) && !byShown && !s.studioWorks.have(studio) {
		name, result, err := s.anilist.StudioMedia(r.Context(), studio, b.Sort, 1, perPage)
		if err != nil {
			s.fail(w, "studio", err)
			return
		}
		go s.fillStudio(studio)

		shown := narrowMedia(result.Media, b)
		s.studioWorks.servedFirst(studio, b.Sort, shown)
		send(w, http.StatusOK, map[string]any{
			"items": s.decorate(r, shown), "page": 1, "hasMore": result.HasNextPage,
			"total":  result.Total - result.Dropped - (len(result.Media) - len(shown)),
			"studio": map[string]any{"id": studio, "name": name},
		})
		return
	}

	list, err := s.studioWorks.get(r.Context(), studio, func() (string, []anilist.Media, error) {
		ctx, cancel := context.WithTimeout(context.WithoutCancel(r.Context()), 5*time.Minute)
		defer cancel()
		return s.anilist.StudioWorks(ctx, studio)
	})
	if err != nil {
		s.fail(w, "studio", err)
		return
	}
	works := narrowMedia(list.works, b)
	sortMedia(works, b.Sort, titles)
	total := len(works)
	from := (page - 1) * perPage
	if page > 1 && !narrows(b) {
		if first := s.studioWorks.firstShown(studio, b.Sort); len(first) > 0 {
			works = slices.DeleteFunc(works, func(m anilist.Media) bool { return slices.Contains(first, m.ID) })
			from -= perPage
		}
	}
	from = min(from, len(works))
	to := min(from+perPage, len(works))
	if page == 1 && !narrows(b) {
		s.studioWorks.servedFirst(studio, b.Sort, works[from:to])
	}
	send(w, http.StatusOK, map[string]any{
		"items": s.decorateOnly(r, works[from:to]), "page": page, "hasMore": to < len(works), "total": total,
		"studio": map[string]any{"id": studio, "name": list.name},
	})
}

func (s *Server) fillStudio(studio int) {
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Minute)
	defer cancel()
	ctx, _ = anilist.WithServed(anilist.LiveFirst(anilist.Background(ctx)))
	if _, err := s.studioWorks.get(ctx, studio, func() (string, []anilist.Media, error) {
		return s.anilist.StudioWorks(ctx, studio)
	}); err != nil {
		s.log.Warn("studio list", "studio", studio, "err", err)
	}
}

func perPageOf(n int) int {
	if n <= 0 {
		return 30
	}
	return min(n, 50)
}

func narrows(b anilist.Browse) bool {
	return b.Search != "" || len(b.Genres)+len(b.Tags)+len(b.Formats)+len(b.Statuses) > 0 || b.Year > 0 || b.Season != ""
}

func narrowMedia(works []anilist.Media, b anilist.Browse) []anilist.Media {
	terms := strings.Fields(foldTitle(b.Search))
	adult := containsFold(b.Genres, "Hentai")
	var out []anilist.Media
	for _, m := range works {
		switch {
		case m.IsAdult != adult && (adult || !b.WithAdult),
			len(terms) > 0 && !titleHas(m, terms),
			!hasAll(m.Genres, b.Genres), !hasAll(tagNames(m), b.Tags),
			len(b.Formats) > 0 && !containsFold(b.Formats, deref(m.Format)),
			len(b.Statuses) > 0 && !containsFold(b.Statuses, deref(m.Status)),
			b.Year > 0 && yearOf(m) != b.Year,
			b.Season != "" && !strings.EqualFold(deref(m.Season), b.Season):
			continue
		}
		out = append(out, m)
	}
	return out
}

var plainQuotes = strings.NewReplacer("’", "'", "‘", "'", "“", `"`, "”", `"`)

func foldTitle(title string) string {
	var out strings.Builder
	for _, r := range norm.NFD.String(strings.ToLower(plainQuotes.Replace(title))) {
		if r < 0x0300 || r > 0x036f {
			out.WriteRune(r)
		}
	}
	return norm.NFC.String(out.String())
}

func titleHas(m anilist.Media, terms []string) bool {
	names := append([]string{deref(m.Title.Romaji), deref(m.Title.English), deref(m.Title.Native), deref(m.Title.UserPreferred)}, m.Synonyms...)
	haystack := foldTitle(strings.Join(names, "\n"))
	for _, t := range terms {
		if !strings.Contains(haystack, t) {
			return false
		}
	}
	return true
}

func yearOf(m anilist.Media) int {
	if m.SeasonYear != nil {
		return *m.SeasonYear
	}
	if m.StartDate.Year != nil {
		return *m.StartDate.Year
	}
	return 0
}

func tagNames(m anilist.Media) []string {
	out := make([]string, 0, len(m.Tags))
	for _, t := range m.Tags {
		out = append(out, t.Name)
	}
	return out
}

func sortMedia(works []anilist.Media, sort, titles string) {
	num := func(p *int) int {
		if p == nil {
			return -1
		}
		return *p
	}
	date := func(m anilist.Media) int {
		d := m.StartDate
		if d.Year == nil {
			return 0
		}
		y, mo, day := *d.Year, 0, 0
		if d.Month != nil {
			mo = *d.Month
		}
		if d.Day != nil {
			day = *d.Day
		}
		return y*10000 + mo*100 + day
	}
	var less func(a, b anilist.Media) int
	desc := func(key func(anilist.Media) int) func(a, b anilist.Media) int {
		return func(a, b anilist.Media) int { return key(b) - key(a) }
	}
	switch strings.ToLower(sort) {
	case "trending":
		less = desc(func(m anilist.Media) int { return num(m.Trending) })
	case "score":
		less = desc(func(m anilist.Media) int { return num(m.AverageScore) })
	case "favourites":
		less = desc(func(m anilist.Media) int { return num(m.Favourites) })
	case "episodes":
		less = desc(func(m anilist.Media) int { return num(m.Episodes) })
	case "newest":
		less = desc(date)
	case "oldest":
		less = func(a, b anilist.Media) int {

			da, db := date(a), date(b)
			if (da == 0) != (db == 0) {
				return db - da
			}
			return da - db
		}
	case "title":
		shown := func(m anilist.Media) string {
			return foldTitle(store.PickTitle(titles, deref(m.Title.Romaji), m.Title.English))
		}
		less = func(a, b anilist.Media) int { return strings.Compare(shown(a), shown(b)) }
	default:
		less = desc(func(m anilist.Media) int { return num(m.Popularity) })
	}
	slices.SortStableFunc(works, func(a, b anilist.Media) int {
		if c := less(a, b); c != 0 {
			return c
		}
		return a.ID - b.ID
	})
}
