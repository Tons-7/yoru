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
	Updated    time.Time
}

func (e Entry) LocalScore() int { return e.Score * 10 }

func MALScore(score int) int {
	if score <= 0 {
		return 0
	}
	return min(10, (score+5)/10)
}

func (e Entry) ListStatus() string {
	if e.Rewatching && strings.EqualFold(e.Status, StatusWatching) {
		return "REPEATING"
	}
	return StatusToAniList(e.Status)
}

type listPage struct {
	Data []struct {
		Node struct {
			ID          int    `json:"id"`
			Title       string `json:"title"`
			NumEpisodes int    `json:"num_episodes"`
		} `json:"node"`
		ListStatus struct {
			Status             string    `json:"status"`
			Score              int       `json:"score"`
			NumEpisodesWatched int       `json:"num_episodes_watched"`
			IsRewatching       bool      `json:"is_rewatching"`
			NumTimesRewatched  int       `json:"num_times_rewatched"`
			UpdatedAt          time.Time `json:"updated_at"`
		} `json:"list_status"`
	} `json:"data"`
	Paging struct {
		Next string `json:"next"`
	} `json:"paging"`
}

const maxPages = 50

func (c *Client) List(ctx context.Context) ([]Entry, error) {
	q := url.Values{
		"fields": {"list_status{status,score,num_episodes_watched,is_rewatching,num_times_rewatched,updated_at},num_episodes"},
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
			out = append(out, Entry{
				AnimeID:    row.Node.ID,
				Title:      row.Node.Title,
				Episodes:   row.Node.NumEpisodes,
				Status:     row.ListStatus.Status,
				Score:      row.ListStatus.Score,
				Watched:    row.ListStatus.NumEpisodesWatched,
				Rewatching: row.ListStatus.IsRewatching,
				Rewatched:  row.ListStatus.NumTimesRewatched,
				Updated:    row.ListStatus.UpdatedAt,
			})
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

func (c *Client) SetProgress(ctx context.Context, animeID, watched int, status string, rewatched, score int, clearScore bool) error {
	if animeID <= 0 {
		return fmt.Errorf("mal: invalid anime id %d", animeID)
	}

	form := url.Values{"num_watched_episodes": {strconv.Itoa(watched)}}
	if rewatched > 0 {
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
