package mal

import (
	"context"
	"errors"
	"fmt"
	"net/http"
	"net/url"
	"strconv"
	"strings"
	"time"
)

const (
	StatusWatching    = "watching"
	StatusCompleted   = "completed"
	StatusOnHold      = "on_hold"
	StatusDropped     = "dropped"
	StatusPlanToWatch = "plan_to_watch"
)

var fromAniList = map[string]string{
	"CURRENT":   StatusWatching,
	"REPEATING": StatusWatching,
	"COMPLETED": StatusCompleted,
	"PAUSED":    StatusOnHold,
	"DROPPED":   StatusDropped,
	"PLANNING":  StatusPlanToWatch,
}

var toAniList = map[string]string{
	StatusWatching:    "CURRENT",
	StatusCompleted:   "COMPLETED",
	StatusOnHold:      "PAUSED",
	StatusDropped:     "DROPPED",
	StatusPlanToWatch: "PLANNING",
}

func Status(status string) string {
	if s, ok := fromAniList[strings.ToUpper(status)]; ok {
		return s
	}
	return ""
}

func StatusToAniList(status string) string {
	return toAniList[strings.ToLower(status)]
}

type Entry struct {
	AnimeID    int
	Title      string
	Episodes   int
	Status     string
	Score      int
	Watched    int
	Rewatching bool
	Rewatched  int
	Finished   string
	Updated    time.Time
}

func (e Entry) LocalScore() int { return e.Score * 10 }

func MALScore(score int) int {
	if score <= 0 {
		return 0
	}
	return max(1, min(10, (score+5)/10))
}

func (e Entry) ListStatus() string {
	partway := strings.EqualFold(e.Status, StatusCompleted) && e.Watched < e.Episodes
	if e.Rewatching && (strings.EqualFold(e.Status, StatusWatching) || partway) {
		return "REPEATING"
	}
	return StatusToAniList(e.Status)
}

func fullDate(date string) string {
	for layout, rest := range map[string]string{"2006": "-00-00", "2006-01": "-00", time.DateOnly: ""} {
		if _, err := time.Parse(layout, date); err == nil {
			return date + rest
		}
	}
	return ""
}

type listNode struct {
	ID          int    `json:"id"`
	Title       string `json:"title"`
	NumEpisodes int    `json:"num_episodes"`
}

type listStatus struct {
	Status             string    `json:"status"`
	Score              int       `json:"score"`
	NumEpisodesWatched int       `json:"num_episodes_watched"`
	IsRewatching       bool      `json:"is_rewatching"`
	NumTimesRewatched  int       `json:"num_times_rewatched"`
	FinishDate         string    `json:"finish_date"`
	UpdatedAt          time.Time `json:"updated_at"`
}

func toEntry(node listNode, s listStatus) Entry {
	return Entry{
		AnimeID:    node.ID,
		Title:      node.Title,
		Episodes:   node.NumEpisodes,
		Status:     s.Status,
		Score:      s.Score,
		Watched:    s.NumEpisodesWatched,
		Rewatching: s.IsRewatching,
		Rewatched:  s.NumTimesRewatched,
		Finished:   fullDate(s.FinishDate),
		Updated:    s.UpdatedAt,
	}
}

type listPage struct {
	Data []struct {
		Node       listNode   `json:"node"`
		ListStatus listStatus `json:"list_status"`
	} `json:"data"`
	Paging struct {
		Next string `json:"next"`
	} `json:"paging"`
}

const (
	maxPages     = 50
	statusFields = "{status,score,num_episodes_watched,is_rewatching,num_times_rewatched,finish_date,updated_at},num_episodes"
)

func (c *Client) Held(ctx context.Context, animeID int) (*Entry, error) {
	var out struct {
		listNode
		Mine *listStatus `json:"my_list_status"`
	}
	q := url.Values{"fields": {"my_list_status" + statusFields}}
	err := c.get(ctx, fmt.Sprintf("%s/anime/%d?%s", c.api, animeID, q.Encode()), &out)
	if e, ok := errors.AsType[*Error](err); ok && e.Status == http.StatusNotFound {
		return nil, nil
	}
	if err != nil || out.Mine == nil {
		return nil, err
	}
	e := toEntry(out.listNode, *out.Mine)
	return &e, nil
}

func (c *Client) List(ctx context.Context) ([]Entry, error) {
	q := url.Values{
		"fields": {"list_status" + statusFields},
		"limit":  {"1000"},
		"nsfw":   {"true"},
	}
	next := c.api + "/users/@me/animelist?" + q.Encode()

	var out []Entry
	for pages := 0; next != ""; pages++ {
		if pages == maxPages {
			return out, fmt.Errorf("mal: the list has more than %d pages", maxPages)
		}
		var page listPage
		if err := c.get(ctx, next, &page); err != nil {
			return out, err
		}

		for _, row := range page.Data {
			out = append(out, toEntry(row.Node, row.ListStatus))
		}
		next = page.Paging.Next
		if next != "" && !sameHost(next, c.api) {
			return out, fmt.Errorf("mal: the list's next page points away from MyAnimeList (%s)", next)
		}
	}
	return out, nil
}

func sameHost(a, b string) bool {
	ua, err1 := url.Parse(a)
	ub, err2 := url.Parse(b)
	return err1 == nil && err2 == nil && ua.Scheme == ub.Scheme && strings.EqualFold(ua.Host, ub.Host)
}

func (c *Client) SetProgress(ctx context.Context, animeID, watched int, status string, rewatched, score int, clearScore, lowerRewatched bool) error {
	if animeID <= 0 {
		return fmt.Errorf("mal: invalid anime id %d", animeID)
	}

	form := url.Values{"num_watched_episodes": {strconv.Itoa(watched)}}
	if rewatched > 0 || lowerRewatched {
		form.Set("num_times_rewatched", strconv.Itoa(rewatched))
	}
	if s := MALScore(score); s > 0 || clearScore {
		form.Set("score", strconv.Itoa(s))
	}
	if s := Status(status); s != "" {
		form.Set("status", s)
		form.Set("is_rewatching", strconv.FormatBool(strings.EqualFold(status, "REPEATING")))
	}

	endpoint := fmt.Sprintf("%s/anime/%d/my_list_status", c.api, animeID)
	return c.do(ctx, "PATCH", endpoint, form, nil)
}

func (c *Client) DeleteEntry(ctx context.Context, animeID int) error {
	err := c.do(ctx, http.MethodDelete, fmt.Sprintf("%s/anime/%d/my_list_status", c.api, animeID), nil, nil)
	if e, ok := errors.AsType[*Error](err); ok && e.Status == http.StatusNotFound {
		return nil
	}
	return err
}

type viewer struct {
	ID      int    `json:"id"`
	Name    string `json:"name"`
	Picture string `json:"picture"`
}

func (c *Client) Viewer(ctx context.Context) (viewer, error) {
	var v viewer
	err := c.get(ctx, c.api+"/users/@me", &v)
	return v, err
}
