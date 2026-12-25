package anilist

import (
	"context"
	"errors"
	"math"
	"slices"
	"strings"
	"time"

	"golang.org/x/time/rate"
)

type Browse struct {
	Search    string
	Genres    []string
	Tags      []string
	Year      int
	Season    string
	Formats   []string
	Statuses  []string
	OnlyAdult bool
	WithAdult bool
	Sort      string

	Page    int
	PerPage int
}

var browseSorts = map[string]string{
	"popular":    "POPULARITY_DESC",
	"trending":   "TRENDING_DESC",
	"score":      "SCORE_DESC",
	"favourites": "FAVOURITES_DESC",
	"newest":     "START_DATE_DESC",
	"oldest":     "START_DATE",
	"title":      "TITLE_ROMAJI",
	"episodes":   "EPISODES_DESC",
}

var sortOrder = []string{"popular", "trending", "score", "newest", "oldest", "favourites", "episodes", "title"}

func BrowseSorts() []string { return slices.Clone(sortOrder) }

var (
	Formats  = []string{"TV", "TV_SHORT", "MOVIE", "SPECIAL", "OVA", "ONA", "MUSIC"}
	Statuses = []string{"FINISHED", "RELEASING", "NOT_YET_RELEASED", "CANCELLED", "HIATUS"}
	Seasons  = []string{"WINTER", "SPRING", "SUMMER", "FALL"}
)

const browseVarDecls = `$search: String, $genres: [String], $tags: [String],
  $year: Int, $season: MediaSeason, $formats: [MediaFormat], $statuses: [MediaStatus],
  $isAdult: Boolean, $sort: [MediaSort]`

const browseMediaArgs = `type: ANIME
      search: $search
      genre_in: $genres
      tag_in: $tags
      seasonYear: $year
      season: $season
      format_in: $formats
      status_in: $statuses
      isAdult: $isAdult
      sort: $sort`

const browseQuery = `query Browse(` + browseVarDecls + `, $page: Int!, $perPage: Int!) {
  Page(page: $page, perPage: $perPage) {
    pageInfo { total currentPage lastPage hasNextPage }
    media(` + browseMediaArgs + `) {` + mediaFields + `}
  }
}`

func (c *Client) BrowseMedia(ctx context.Context, b Browse) (DiscoverPage, error) {
	vars := browseVars(b)
	page, perPage := max(b.Page, 1), clamp(b.PerPage, 30, 50)
	vars["page"], vars["perPage"] = page, perPage

	var out struct {
		Page struct {
			PageInfo struct {
				HasNextPage bool `json:"hasNextPage"`
			} `json:"pageInfo"`
			Media []Media `json:"media"`
		} `json:"Page"`
	}
	if err := c.Query(b.asking(ctx), browseQuery, vars, &out); err != nil {
		return DiscoverPage{}, err
	}
	more := out.Page.PageInfo.HasNextPage && len(out.Page.Media) > 0 && page*perPage < BrowseCap
	return DiscoverPage{Media: out.Page.Media, HasNextPage: more}, nil
}

const BrowseCap = 5000

var (
	ErrBusy        = errors.New("anilist: request budget busy")
	ErrUnreachable = errors.New("anilist: unreachable")
)

func Down(err error) bool {
	if errors.Is(err, ErrBusy) || errors.Is(err, ErrUnreachable) || errors.Is(err, ErrDown) {
		return true
	}
	_, answered := errors.AsType[Errors](err)
	return answered && unreachable(context.Background(), err)
}

const countReserve = 3

const (
	countPage  = 50
	countPages = BrowseCap / countPage
	spareWait  = 10 * time.Second
)

const countQuery = `query Count(` + browseVarDecls + `, $page: Int!) {
  Page(page: $page, perPage: 50) {
    pageInfo { hasNextPage }
    media(` + browseMediaArgs + `) { id }
  }
}`

type Counting struct {
	low, high int
	full      int
	fullItems int
	tries     []int
}

func CountFrom(last int) *Counting {
	s := &Counting{low: 1, high: countPages}
	if last > 0 {
		k := min((last-1)/countPage+1, countPages)
		s.tries = []int{k, k + 1, k - 1}
	}
	return s
}

func (s *Counting) next() int {
	for len(s.tries) > 0 {
		k := s.tries[0]
		s.tries = s.tries[1:]
		if k >= s.low && k <= s.high {
			return k
		}
	}
	if s.high == countPages && s.low > countPages/2 {
		return countPages
	}
	if s.high > 4*s.low {
		return int(math.Sqrt(float64(s.low * s.high)))
	}
	return (s.low + s.high) / 2
}

func (b Browse) everything() bool {
	return b.Search == "" && len(b.Genres)+len(b.Tags)+len(b.Formats)+len(b.Statuses) == 0 && b.Year == 0 && b.Season == "" && !b.OnlyAdult
}

func (c *Client) BrowseCount(ctx context.Context, b Browse, s *Counting, known int) (int, error) {
	if s.low = max(s.low, min((known-1)/countPage+1, countPages)); s.low > s.high {
		s.high = countPages
	}
	if b.everything() && s.full == 0 && len(s.tries) == 0 {
		s.tries = []int{countPages}
	}
	for {
		if s.low > s.high {
			if s.full == s.high {
				return s.fullItems, nil
			}
			s.low = s.full + 1
		}
		if err := c.spare(ctx); err != nil {
			return 0, err
		}
		k := s.next()
		items, more, err := c.countOn(ctx, b, k)
		if err != nil {
			return 0, err
		}
		upTo := (k-1)*countPage + items
		switch {
		case items == 0:
			s.high = k - 1
		case !more || k == countPages:
			return upTo, nil
		default:
			s.low, s.full, s.fullItems = k+1, k, upTo
		}
	}
}

func (c *Client) spare(ctx context.Context) error {
	for until := time.Now().Add(spareWait); ; {
		if c.isDown() {
			return ErrBusy
		}
		if c.limiter.Limit() == rate.Inf {
			return nil
		}
		if c.quotaLow() > 0 || time.Now().After(until) {
			return ErrBusy
		}
		if c.limiter.Tokens() >= countReserve {
			return nil
		}
		select {
		case <-ctx.Done():
			return ctx.Err()
		case <-time.After(250 * time.Millisecond):
		}
	}
}

func (c *Client) countOn(ctx context.Context, b Browse, page int) (items int, more bool, err error) {
	vars := browseVars(b)
	vars["page"] = page
	var out struct {
		Page struct {
			PageInfo struct {
				HasNextPage bool `json:"hasNextPage"`
			} `json:"pageInfo"`
			Media []struct{ ID int } `json:"media"`
		} `json:"Page"`
	}
	if err := c.Query(Fresh(ownAnswer(b.asking(ctx))), countQuery, vars, &out); err != nil {
		return 0, false, err
	}
	return len(out.Page.Media), out.Page.PageInfo.HasNextPage, nil
}

func browseVars(b Browse) map[string]any {
	vars := map[string]any{"isAdult": nil}

	setString(vars, "search", b.Search)
	setList(vars, "genres", b.Genres)
	setList(vars, "tags", b.Tags)
	setList(vars, "formats", upperAll(b.Formats))
	setList(vars, "statuses", upperAll(b.Statuses))
	setString(vars, "season", strings.ToUpper(b.Season))

	if b.Year > 0 {
		vars["year"] = b.Year
	}
	switch {
	case b.OnlyAdult || hasGenre(b.Genres, "Hentai"):
		vars["isAdult"] = true
	case b.WithAdult:
		delete(vars, "isAdult")
	default:
		vars["isAdult"] = false
	}

	sort := browseSorts[strings.ToLower(b.Sort)]
	if sort == "" {
		sort = "POPULARITY_DESC"
		if b.Search != "" {
			sort = "SEARCH_MATCH"
		}
	}
	vars["sort"] = []string{sort}
	return vars
}

const genreQuery = `query { GenreCollection MediaTagCollection { name category isAdult } }`

type TagOption struct {
	Name     string `json:"name"`
	Category string `json:"category"`
	IsAdult  bool   `json:"isAdult"`
}

func (c *Client) Vocabulary(ctx context.Context) ([]string, []TagOption, error) {
	var out struct {
		Genres []string    `json:"GenreCollection"`
		Tags   []TagOption `json:"MediaTagCollection"`
	}
	err := c.Query(ctx, genreQuery, nil, &out)
	return out.Genres, out.Tags, err
}

func setString(vars map[string]any, key, value string) {
	if v := strings.TrimSpace(value); v != "" {
		vars[key] = v
	}
}

func setList(vars map[string]any, key string, values []string) {
	if len(values) > 0 {
		vars[key] = values
	}
}

func hasGenre(genres []string, want string) bool {
	for _, g := range genres {
		if strings.EqualFold(strings.TrimSpace(g), want) {
			return true
		}
	}
	return false
}

func upperAll(in []string) []string {
	out := make([]string, 0, len(in))
	for _, v := range in {
		if v = strings.ToUpper(strings.TrimSpace(v)); v != "" {
			out = append(out, v)
		}
	}
	return out
}

func clamp(v, fallback, maximum int) int {
	if v <= 0 {
		return fallback
	}
	return min(v, maximum)
}
