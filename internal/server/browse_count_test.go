package server

import (
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"strings"
	"sync/atomic"
	"testing"

	"yoru/internal/config"
)

func TestBrowseCountIsRememberedAndFollowsThePages(t *testing.T) {
	var results, counted atomic.Int64
	h := newHarness(t, config.Config{}, func(w http.ResponseWriter, r *http.Request) {
		var req struct {
			Query     string `json:"query"`
			Variables struct {
				Page    int `json:"page"`
				PerPage int `json:"perPage"`
			} `json:"variables"`
		}
		json.NewDecoder(r.Body).Decode(&req)
		perPage := req.Variables.PerPage
		if strings.HasPrefix(req.Query, "query Count") {
			counted.Add(1)
			perPage = 50
		}
		left := int(results.Load()) - (req.Variables.Page-1)*perPage
		var media []string
		for i := range min(max(left, 0), perPage) {
			media = append(media, fmt.Sprintf(`{"id":%d}`, i+1))
		}
		fmt.Fprintf(w, `{"data":{"Page":{"pageInfo":{"hasNextPage":%t},"media":[%s]}}}`, left > perPage, strings.Join(media, ","))
	})
	count := func(query string, want int, most int64) {
		t.Helper()
		before := counted.Load()
		code, body := h.call(t, "GET", "/api/browse/count?perPage=42&"+query, "")
		if n, _ := body["count"].(float64); code != http.StatusOK || int(n) != want {
			t.Errorf("%s: answered %d %v, want %d", query, code, body, want)
		}
		if asked := counted.Load() - before; asked > most {
			t.Errorf("%s: asked AniList %d times, want at most %d", query, asked, most)
		}
	}
	open := func(query string) {
		t.Helper()
		if code, body := h.call(t, "GET", "/api/browse?genres=Romance,Comedy&perPage=42&"+query, ""); code != http.StatusOK {
			t.Fatalf("%s: %d %v", query, code, body)
		}
	}

	results.Store(400)
	count("genres=Romance,Comedy&page=1", 400, 9)
	count("genres=Comedy,Romance&page=3&sort=score", 400, 0)
	h.server.counts = browseCounts{}
	count("genres=Romance,Comedy&page=1", 400, 0)

	results.Store(430)
	count("genres=Romance,Comedy&page=10", 430, 2)

	results.Store(425)
	open("page=11")
	count("genres=Romance,Comedy&page=1", 425, 0)

	results.Store(390)
	open("page=11&sort=score")
	count("genres=Romance,Comedy", 390, 9)

	if _, err := h.db.W.Exec(`UPDATE http_cache SET fetched_at = fetched_at - 86400`); err != nil {
		t.Fatal(err)
	}
	results.Store(393)
	count("genres=Romance,Comedy&page=1", 393, 1)
}

func TestOneCountAtATimePerFilter(t *testing.T) {
	var asked atomic.Int64
	h := newHarness(t, config.Config{}, func(w http.ResponseWriter, r *http.Request) {
		asked.Add(1)
		io.WriteString(w, `{"data":{"Page":{"pageInfo":{"hasNextPage":false},"media":[{"id":1},{"id":2}]}}}`)
	})
	done := make(chan float64)
	for range 5 {
		go func() {
			_, body := h.call(t, "GET", "/api/browse/count?q=naruto", "")
			n, _ := body["count"].(float64)
			done <- n
		}()
	}
	first := <-done
	for range 4 {
		if n := <-done; n != first || n == 0 {
			t.Errorf("counted %v and %v", first, n)
		}
	}
	if asked.Load() != 1 {
		t.Errorf("five viewers asked AniList %d times, want once", asked.Load())
	}
}
