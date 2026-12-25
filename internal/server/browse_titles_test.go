package server

import (
	"cmp"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"testing"

	"yoru/internal/config"
)

type fakeTitle struct {
	id              int
	romaji, english string
}

func (f fakeTitle) node() string {
	english := "null"
	if f.english != "" {
		english = strconv.Quote(f.english)
	}
	return fmt.Sprintf(`{"id":%d,"type":"ANIME","title":{"romaji":%q,"english":%s}}`, f.id, f.romaji, english)
}

func titleCatalogue(t *testing.T, shows []fakeTitle) (*harness, *int, *[]map[string]any) {
	t.Helper()
	shows = slices.Clone(shows)
	slices.SortFunc(shows, func(a, b fakeTitle) int { return cmp.Compare(a.romaji, b.romaji) })
	alias := regexp.MustCompile(`p(\d+): Page\(page: (\d+), perPage: (\d+)\)`)
	pagesOf := func(page, perPage int) (string, bool) {
		from := min((page-1)*perPage, len(shows))
		to := min(from+perPage, len(shows))
		var nodes []string
		for _, s := range shows[from:to] {
			nodes = append(nodes, s.node())
		}
		return strings.Join(nodes, ","), to < len(shows)
	}
	asked, sent := 0, []map[string]any{}
	h := newHarness(t, config.Config{}, func(w http.ResponseWriter, r *http.Request) {
		var req struct {
			Query     string         `json:"query"`
			Variables map[string]any `json:"variables"`
		}
		json.NewDecoder(r.Body).Decode(&req)
		if ids, ok := req.Variables["ids"].([]any); ok {
			var nodes []string
			for _, s := range shows {
				if slices.Contains(ids, any(float64(s.id))) {
					nodes = append(nodes, s.node())
				}
			}
			fmt.Fprintf(w, `{"data":{"Page":{"pageInfo":{},"media":[%s]}}}`, strings.Join(nodes, ","))
			return
		}
		sent = append(sent, req.Variables)
		found := alias.FindAllStringSubmatch(req.Query, -1)
		if len(found) == 0 {
			page, _ := req.Variables["page"].(float64)
			perPage, _ := req.Variables["perPage"].(float64)
			nodes, more := pagesOf(int(page), int(perPage))
			fmt.Fprintf(w, `{"data":{"Page":{"pageInfo":{"hasNextPage":%t},"media":[%s]}}}`, more, nodes)
			return
		}
		asked += len(found)
		var parts []string
		for _, m := range found {
			page, _ := strconv.Atoi(m[2])
			perPage, _ := strconv.Atoi(m[3])
			nodes, more := pagesOf(page, perPage)
			parts = append(parts, fmt.Sprintf(`"p%s":{"pageInfo":{"hasNextPage":%t},"media":[%s]}`, m[1], more, nodes))
		}
		io.WriteString(w, `{"data":{`+strings.Join(parts, ",")+`}}`)
	})
	return h, &asked, &sent
}

func shownTitles(body map[string]any) []string {
	items, _ := body["items"].([]any)
	var out []string
	for _, it := range items {
		out = append(out, it.(map[string]any)["title"].(string))
	}
	return out
}

func TestBrowseSortsByTheTitleShown(t *testing.T) {
	h, asked, _ := titleCatalogue(t, []fakeTitle{
		{1, "Shingeki no Kyojin", "Attack on Titan"},
		{2, "Bakuman.", ""},
		{3, "Kimetsu no Yaiba", "Demon Slayer"},
		{4, "Aoashi", "Zoom In"},
	})
	_, body := h.do(t, "GET", "/api/browse?sort=title&year=2020&perPage=3")
	if got := shownTitles(body); fmt.Sprint(got) != "[Attack on Titan Bakuman. Demon Slayer]" || body["hasMore"] != true {
		t.Errorf("page 1 = %v, more %v", got, body["hasMore"])
	}
	_, body = h.do(t, "GET", "/api/browse?sort=title&year=2020&perPage=3&page=2")
	if got := shownTitles(body); fmt.Sprint(got) != "[Zoom In]" || body["hasMore"] != false {
		t.Errorf("page 2 = %v, more %v", got, body["hasMore"])
	}
	if *asked != 2 {
		t.Errorf("AniList was asked for %d pages of titles, want 2 for both pages together", *asked)
	}

	if err := h.store.SetSetting(t.Context(), "display.titles", "romaji"); err != nil {
		t.Fatal(err)
	}
	_, body = h.do(t, "GET", "/api/browse?sort=title&year=2020&perPage=3")
	if got := shownTitles(body); fmt.Sprint(got) != "[Aoashi Bakuman. Kimetsu no Yaiba]" || *asked != 2 {
		t.Errorf("Japanese names = %v after %d pages of titles", got, *asked)
	}
}

func TestBrowseSaysWhenAListIsTooLongToSortByEnglishNames(t *testing.T) {
	for _, tc := range []struct{ shows, asked int }{{400, 9}, {401, 2}} {
		var shows []fakeTitle
		for i := range tc.shows {
			shows = append(shows, fakeTitle{i + 1, fmt.Sprintf("R%04d", i), fmt.Sprintf("E%04d", tc.shows-i)})
		}
		h, asked, _ := titleCatalogue(t, shows)
		_, body := h.do(t, "GET", "/api/browse?sort=title&perPage=42")
		long := tc.shows > 400
		want := "E0001"
		if long {
			want = fmt.Sprintf("E%04d", tc.shows)
		}
		if got := shownTitles(body); len(got) != 42 || got[0] != want || (body["japaneseOrder"] == true) != long || *asked != tc.asked {
			t.Errorf("%d shows: first %v, Japanese order %v, %d pages of titles", tc.shows, got[:min(1, len(got))], body["japaneseOrder"], *asked)
		}
	}
}

func TestASearchFindsAdultTitlesOnlyWhenTheyAreOn(t *testing.T) {
	h, _, sent := titleCatalogue(t, []fakeTitle{{1, "Some Show", ""}})
	ask := func(target string) any {
		t.Helper()
		*sent = nil
		if res, _ := h.do(t, "GET", target); res.StatusCode != http.StatusOK || len(*sent) == 0 {
			t.Fatalf("%s: status %d, %d requests", target, res.StatusCode, len(*sent))
		}
		adult, limited := (*sent)[0]["isAdult"]
		if !limited {
			return "both"
		}
		return adult
	}
	if got := ask("/api/browse?q=some&adult=true"); got != false {
		t.Errorf("adult titles off: a search asks for isAdult %v, want false", got)
	}
	if err := h.store.SetSetting(t.Context(), "home.adult_picks", "true"); err != nil {
		t.Fatal(err)
	}
	for target, want := range map[string]any{
		"/api/browse?q=some":               "both",
		"/api/browse/count?q=some":         "both",
		"/api/browse?q=some&genres=Hentai": true,
		"/api/browse?year=2020":            false,
	} {
		if got := ask(target); got != want {
			t.Errorf("adult titles on: %s asks for isAdult %v, want %v", target, got, want)
		}
	}
}

func TestAStudioSearchFindsAdultTitlesOnlyWhenTheyAreOn(t *testing.T) {
	h, _ := studioHarnessOf(t, func(int) (string, bool) {
		return `{"id":1,"title":{"romaji":"Night One"},"type":"ANIME"},{"id":2,"title":{"romaji":"Night Two"},"isAdult":true,"type":"ANIME"}`, false
	})
	if ids, _ := browseIDs(t, h, "/api/browse?studio=9&q=night"); fmt.Sprint(ids) != "[1]" {
		t.Errorf("adult titles off: %v, want [1]", ids)
	}
	if err := h.store.SetSetting(t.Context(), "home.adult_picks", "true"); err != nil {
		t.Fatal(err)
	}
	if ids, _ := browseIDs(t, h, "/api/browse?studio=9&q=night"); fmt.Sprint(ids) != "[1 2]" {
		t.Errorf("adult titles on: %v, want both", ids)
	}
	if ids, _ := browseIDs(t, h, "/api/browse?studio=9&genres="); fmt.Sprint(ids) != "[1]" {
		t.Errorf("the studio's list without a search: %v, want [1]", ids)
	}
}
