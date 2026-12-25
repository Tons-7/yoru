package anilist

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"strings"
	"testing"
	"testing/synctest"
	"time"

	"golang.org/x/time/rate"
)

func sentVars(t *testing.T, b Browse) map[string]any {
	t.Helper()
	var vars map[string]any
	c := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		var req struct {
			Variables map[string]any `json:"variables"`
		}
		decode(t, r, &req)
		vars = req.Variables
		io.WriteString(w, `{"data":{"Page":{"pageInfo":{},"media":[]}}}`)
	})
	if _, err := c.BrowseMedia(context.Background(), b); err != nil {
		t.Fatal(err)
	}
	return vars
}

func TestBrowseHentaiGenreIncludesAdultTitles(t *testing.T) {
	if got := sentVars(t, Browse{Genres: []string{"Action"}})["isAdult"]; got != false {
		t.Fatalf("isAdult = %v for a normal genre, want false", got)
	}
	if got := sentVars(t, Browse{Genres: []string{"Romance", "hentai"}})["isAdult"]; got != true {
		t.Fatalf("isAdult = %v with Hentai chosen, want true", got)
	}
}

func sortVar(t *testing.T, vars map[string]any) string {
	t.Helper()
	list, ok := vars["sort"].([]any)
	if !ok || len(list) != 1 {
		t.Fatalf("sort = %#v", vars["sort"])
	}
	return list[0].(string)
}

func TestBrowseKeepsTheSortTheUserChose(t *testing.T) {
	for _, tc := range []struct {
		name string
		b    Browse
		want string
	}{
		{"nothing chosen", Browse{}, "POPULARITY_DESC"},
		{"a sort alone", Browse{Sort: "score"}, "SCORE_DESC"},
		{"a search alone falls back to relevance", Browse{Search: "conan"}, "SEARCH_MATCH"},
		{"searching and sorting", Browse{Search: "conan", Sort: "score"}, "SCORE_DESC"},
		{"with the other filters", Browse{Search: "conan", Formats: []string{"MOVIE"}, Sort: "newest"}, "START_DATE_DESC"},
		{"an unknown sort is not honoured", Browse{Search: "conan", Sort: "nonsense"}, "SEARCH_MATCH"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			if got := sortVar(t, sentVars(t, tc.b)); got != tc.want {
				t.Errorf("sort = %s, want %s", got, tc.want)
			}
		})
	}
}

type countedList struct{ results, asked int }

func (l *countedList) answer(r *http.Request) (*http.Response, error) {
	var req struct {
		Query     string         `json:"query"`
		Variables map[string]any `json:"variables"`
	}
	if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
		return nil, err
	}
	l.asked += strings.Count(req.Query, "Page(")
	page, _ := req.Variables["page"].(float64)
	reach := min(l.results, BrowseCap)
	items := clamp(reach-(int(page)-1)*50, 0, 50)
	media := strings.TrimSuffix(strings.Repeat(`{"id":1},`, items), ",")
	return reply(200, fmt.Sprintf(`{"data":{"Page":{"pageInfo":{"hasNextPage":%t},"media":[%s]}}}`, int(page)*50 < reach, media)), nil
}

func TestBrowseCountIsExactForFewQuestions(t *testing.T) {
	romance := Browse{Genres: []string{"Romance"}}
	count := func(results int, b Browse, s *Counting, known int) (n, asked int) {
		t.Helper()
		list := &countedList{results: results}
		n, err := answering(list.answer).BrowseCount(t.Context(), b, s, known)
		if err != nil {
			t.Fatal(err)
		}
		return n, list.asked
	}
	most, all, lists := 0, 0, 0
	for results := 1; results <= 5200; results += 7 {
		n, asked := count(results, romance, CountFrom(0), min(results, 43))
		if want := min(results, BrowseCap); n != want {
			t.Fatalf("%d results: counted %d", results, n)
		}
		most, all, lists = max(most, asked), all+asked, lists+1
	}
	t.Logf("a first count asks %.1f questions, at most %d", float64(all)/float64(lists), most)
	if most > 10 || all > 7*lists {
		t.Errorf("a first count asks up to %d questions", most)
	}
	for _, edge := range []int{0, 1, 49, 50, 51, 100, 4950, 4951, 4999, 5000} {
		if n, _ := count(edge, romance, CountFrom(0), 1); n != edge {
			t.Errorf("%d results: counted %d", edge, n)
		}
	}
	for _, again := range []struct{ last, now, questions int }{
		{2510, 2510, 1}, {2510, 2514, 1}, {2510, 2502, 1}, {2549, 2553, 2}, {2502, 2498, 2}, {5000, 5000, 1}, {300, 1900, 9},
	} {
		if n, asked := count(again.now, romance, CountFrom(again.last), 43); n != again.now || asked > again.questions {
			t.Errorf("%d results, %d last time: counted %d with %d questions, want at most %d", again.now, again.last, n, asked, again.questions)
		}
	}
	if n, asked := count(20000, Browse{}, CountFrom(0), 43); n != BrowseCap || asked != 1 {
		t.Errorf("the whole catalogue: counted %d with %d questions", n, asked)
	}
	if n, asked := count(20000, romance, CountFrom(0), 43); n != BrowseCap || asked > 4 {
		t.Errorf("a genre longer than AniList lists: counted %d with %d questions", n, asked)
	}
	if n, _ := count(120, romance, CountFrom(0), 1000); n != 120 {
		t.Errorf("a list that got shorter: counted %d", n)
	}
}

func TestBrowseCountLeavesRequestsForPages(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		list := &countedList{results: 2500}
		var c *Client
		c = answering(func(r *http.Request) (*http.Response, error) {
			if left := c.limiter.Tokens(); left < countReserve-1 {
				t.Errorf("counting left %.1f requests", left)
			}
			return list.answer(r)
		})
		c.limiter = rate.NewLimiter(rate.Every(2*time.Second), 5)
		c.limiter.AllowN(time.Now(), 5)
		if n, err := c.BrowseCount(t.Context(), Browse{Genres: []string{"Romance"}}, CountFrom(0), 43); n != 2500 || err != nil {
			t.Errorf("counted %d, %v", n, err)
		}
	})
}

func TestBrowseCountGoesOnWhereItStopped(t *testing.T) {
	list := &countedList{results: 2500}
	var c *Client
	c = answering(func(r *http.Request) (*http.Response, error) {
		res, err := list.answer(r)
		if list.asked == 3 {
			c.noteQuota(quotaReserve)
		}
		return res, err
	})
	c.limiter = rate.NewLimiter(1000, 50)
	romance, s := Browse{Genres: []string{"Romance"}}, CountFrom(0)
	if _, err := c.BrowseCount(t.Context(), romance, s, 43); !errors.Is(err, ErrBusy) || list.asked != 3 {
		t.Fatalf("err = %v after %d questions, want ErrBusy once AniList has little left", err, list.asked)
	}
	c.noteQuota(quotaReserve + 10)
	if n, err := c.BrowseCount(t.Context(), romance, s, 43); n != 2500 || err != nil || list.asked > 9 {
		t.Errorf("counted %d with %d questions, %v; want what was learned kept", n, list.asked, err)
	}
}

func TestBrowseEndsWhereAniListEnds(t *testing.T) {
	c := testClient(t, func(w http.ResponseWriter, _ *http.Request) {
		io.WriteString(w, `{"data":{"Page":{"pageInfo":{"hasNextPage":true},"media":[{"id":1}]}}}`)
	})
	for page, more := range map[int]bool{119: true, 120: false} {
		if got, err := c.BrowseMedia(t.Context(), Browse{Page: page, PerPage: 42}); err != nil || got.HasNextPage != more {
			t.Errorf("page %d offers another page: %v, %v", page, got.HasNextPage, err)
		}
	}
}

func TestBrowseCountRestsWhileAniListIsDown(t *testing.T) {
	asked := 0
	c := testClient(t, func(w http.ResponseWriter, _ *http.Request) {
		asked++
		w.WriteHeader(http.StatusServiceUnavailable)
	})
	c.markDown()
	if _, err := c.BrowseCount(t.Context(), Browse{}, CountFrom(0), 1); !errors.Is(err, ErrBusy) || asked != 0 {
		t.Fatalf("err = %v after %d requests, want ErrBusy without asking AniList", err, asked)
	}
}

func TestRandomSendsFiltersAsVariables(t *testing.T) {
	var vars map[string]any
	c := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		var req struct {
			Variables map[string]any `json:"variables"`
		}
		decode(t, r, &req)
		vars = req.Variables
		io.WriteString(w, `{"data":{"Page":{"pageInfo":{"total":40},"media":[{"id":5}]}}}`)
	})

	m, err := c.Random(context.Background(), "tv", []string{"Romance", "Comedy"}, 2019)
	if err != nil || m.ID != 5 {
		t.Fatalf("media=%+v err=%v", m, err)
	}
	if vars["format"] != "TV" || vars["year"] != float64(2019) || vars["isAdult"] != false {
		t.Fatalf("vars = %v", vars)
	}
	if g, _ := vars["genres"].([]any); len(g) != 2 {
		t.Fatalf("genres = %v", vars["genres"])
	}
	if page := vars["page"].(float64); page < 1 || page > 500 {
		t.Fatalf("page = %v", page)
	}

	c.Random(context.Background(), "tv", []string{"Romance", "Comedy"}, 2019)
	if page := vars["page"].(float64); page < 1 || page > 40 {
		t.Fatalf("second page = %v, want within the known total of 40", page)
	}
}

func TestRandomHentaiDropsThePopularityFloor(t *testing.T) {
	var vars map[string]any
	c := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		var req struct {
			Variables map[string]any `json:"variables"`
		}
		decode(t, r, &req)
		vars = req.Variables
		io.WriteString(w, `{"data":{"Page":{"pageInfo":{"total":1},"media":[{"id":9}]}}}`)
	})
	if _, err := c.Random(context.Background(), "", []string{"Hentai"}, 0); err != nil {
		t.Fatal(err)
	}
	if vars["isAdult"] != true || vars["floor"] != float64(0) {
		t.Fatalf("vars = %v", vars)
	}
	if _, present := vars["format"]; present {
		t.Fatal("empty format was sent")
	}
}

func TestRandomReportsNoMatch(t *testing.T) {
	c := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		io.WriteString(w, `{"data":{"Page":{"pageInfo":{"total":0},"media":[]}}}`)
	})
	if _, err := c.Random(context.Background(), "", []string{"Nothing"}, 0); err == nil {
		t.Fatal("expected an error when nothing matches")
	}
}

func TestASearchWithAdultTitlesAsksSignedOut(t *testing.T) {
	var login []string
	c := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		login = append(login, r.Header.Get("Authorization"))
		io.WriteString(w, `{"data":{"Page":{"pageInfo":{},"media":[]}}}`)
	})
	c.SetToken("mine")
	for _, withAdult := range []bool{false, true} {
		if _, err := c.BrowseMedia(t.Context(), Browse{Search: "x", WithAdult: withAdult}); err != nil {
			t.Fatal(err)
		}
	}
	if len(login) != 2 || login[0] == "" || login[1] != "" {
		t.Errorf("logins sent = %q, want none for the search that includes adult titles", login)
	}
}
