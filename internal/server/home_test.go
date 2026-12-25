package server

import (
	"context"
	"encoding/json"
	"io"
	"net/http"
	"slices"
	"strconv"
	"strings"
	"testing"

	"yoru/internal/config"
	"yoru/internal/store"
)

func fakeShows(w http.ResponseWriter, body []byte, shows map[int]string) {
	var asked struct {
		Variables struct {
			IDs []int `json:"ids"`
		} `json:"variables"`
	}
	json.Unmarshal(body, &asked)
	var media []string
	for _, id := range asked.Variables.IDs {
		status, known := shows[id]
		if !known {
			continue
		}
		n := strconv.Itoa(id)
		media = append(media, `{"id":`+n+`,"status":"`+status+`","title":{"romaji":"Show `+n+`"}}`)
	}
	io.WriteString(w, `{"data":{"Page":{"pageInfo":{"hasNextPage":false},"media":[`+strings.Join(media, ",")+`]}}}`)
}

func seedList(t *testing.T, h *harness, entries map[int][2]any) {
	t.Helper()
	var shows []store.Anime
	var list []store.Entry
	for id, e := range entries {
		status, score := e[0].(string), e[1].(int)
		shows = append(shows, store.Anime{ID: id, Romaji: "Show"})
		list = append(list, store.Entry{ID: id, AnimeID: id, Status: &status, Score: score})
	}
	if _, err := h.store.ImportList(context.Background(), shows, list, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
}

func TestForYouWeighsTheFavouritesRecommendations(t *testing.T) {
	asked := 0
	h := newHarness(t, config.Config{}, func(w http.ResponseWriter, r *http.Request) {
		body, _ := io.ReadAll(r.Body)
		if strings.Contains(string(body), "recommendations(") {
			asked++
			node := func(id, rating int) string {
				return `{"rating":` + strconv.Itoa(rating) + `,"mediaRecommendation":{"id":` + strconv.Itoa(id) + `,"type":"ANIME"}}`
			}
			adult := `{"rating":99,"mediaRecommendation":{"id":13,"type":"ANIME","isAdult":true}}`
			io.WriteString(w, `{"data":{"m0":{"id":1,"recommendations":{"nodes":[`+node(10, 50)+`,`+node(11, 30)+`,`+node(2, 99)+`,`+adult+`]}},`+
				`"m1":{"id":2,"recommendations":{"nodes":[`+node(11, 40)+`,`+node(12, 10)+`]}}}}`)
			return
		}
		fakeShows(w, body, map[int]string{10: "FINISHED", 11: "FINISHED", 12: "RELEASING", 13: "FINISHED"})
	})
	seedList(t, h, map[int][2]any{1: {"COMPLETED", 90}, 2: {"COMPLETED", 70}})

	for range 2 {
		code, body := h.call(t, "GET", "/api/home/for-you", "")
		items, _ := body["items"].([]any)
		var ids []float64
		for _, it := range items {
			ids = append(ids, it.(map[string]any)["id"].(float64))
		}
		if code != http.StatusOK || len(ids) != 3 || ids[0] != 11 || ids[1] != 10 || ids[2] != 12 {
			t.Fatalf("for you: %d %v, want 11 (after both), 10, 12; never 2, on the list, or 13, adult", code, ids)
		}
	}
	if asked != 1 {
		t.Errorf("AniList asked for recommendations %d times, want once a day", asked)
	}

	if code, _ := h.call(t, "POST", "/api/prefs", `{"key":"home.adult_picks","value":"true"}`); code != http.StatusOK {
		t.Fatalf("allowing adult titles: %d", code)
	}
	shown := map[int]bool{}
	_, body := h.call(t, "GET", "/api/home/for-you", "")
	for _, it := range body["items"].([]any) {
		shown[int(it.(map[string]any)["id"].(float64))] = true
	}
	if !shown[13] {
		t.Errorf("with adult titles allowed: %v, want 13 among them", body["items"])
	}
}

func TestForYouLeavesOutAShowAniListLost(t *testing.T) {
	h := newHarness(t, config.Config{}, func(w http.ResponseWriter, r *http.Request) {
		body, _ := io.ReadAll(r.Body)
		if q := string(body); strings.Contains(q, "recommendations(") {
			if strings.Contains(q, "Media(id: 2,") {
				w.WriteHeader(http.StatusNotFound)
				io.WriteString(w, `{"data":{"m0":null},"errors":[{"message":"Not Found.","status":404}]}`)
				return
			}
			io.WriteString(w, `{"data":{"m0":{"id":1,"recommendations":{"nodes":[{"rating":5,"mediaRecommendation":{"id":10,"type":"ANIME"}}]}}}}`)
			return
		}
		fakeShows(w, body, map[int]string{10: "FINISHED"})
	})
	seedList(t, h, map[int][2]any{1: {"COMPLETED", 90}, 2: {"COMPLETED", 70}})
	code, body := h.call(t, "GET", "/api/home/for-you", "")
	items, _ := body["items"].([]any)
	if code != http.StatusOK || len(items) != 1 || items[0].(map[string]any)["id"] != float64(10) {
		t.Fatalf("for you: %d %v, want 10 from the show still there", code, body)
	}
}

func TestAdultTitlesStayOutOfTheRailsUnlessAllowed(t *testing.T) {
	show := func(id int, adult bool) string {
		n := strconv.Itoa(id)
		return `{"id":` + n + `,"status":"FINISHED","isAdult":` + strconv.FormatBool(adult) + `,"title":{"romaji":"Show ` + n + `"}}`
	}
	h := newHarness(t, config.Config{}, func(w http.ResponseWriter, r *http.Request) {
		body, _ := io.ReadAll(r.Body)
		if strings.Contains(string(body), "mediaRecommendation") {
			io.WriteString(w, `{"data":{"Media":{"genres":[],"recommendations":{"nodes":[{"rating":9,"mediaRecommendation":`+show(10, false)+
				`},{"rating":8,"mediaRecommendation":`+show(11, true)+`},{"rating":7,"mediaRecommendation":`+show(12, true)+`}]}}}}`)
			return
		}
		io.WriteString(w, `{"data":{"Page":{"pageInfo":{"hasNextPage":false},"media":[`+show(2, false)+`,`+show(3, true)+`]}}}`)
	})
	ctx := context.Background()
	seedList(t, h, map[int][2]any{1: {"COMPLETED", 0}, 12: {"PLANNING", 0}})
	if err := h.store.SaveRelations(ctx, []int{1},
		[]store.Relation{{AnimeID: 1, RelatedID: 2, Kind: "SEQUEL"}, {AnimeID: 1, RelatedID: 3, Kind: "SEQUEL"}}); err != nil {
		t.Fatal(err)
	}
	listed := func(target string) string {
		t.Helper()
		code, body := h.call(t, "GET", target, "")
		if code != http.StatusOK {
			t.Fatalf("%s: %d %v", target, code, body)
		}
		ids := []string{}
		for _, it := range body["items"].([]any) {
			ids = append(ids, strconv.Itoa(int(it.(map[string]any)["id"].(float64))))
		}
		slices.Sort(ids)
		return strings.Join(ids, " ")
	}
	if got := listed("/api/home/sequels"); got != "2" {
		t.Errorf("sequels: %s, want 2", got)
	}
	if got := listed("/api/recommend?anime=1"); got != "10 12" {
		t.Errorf("more like this: %s, want 10 and 12, which is on the list", got)
	}
	if _, err := h.db.W.Exec(`UPDATE anime SET is_adult = 1 WHERE id = 1`); err != nil {
		t.Fatal(err)
	}
	if got := listed("/api/recommend?anime=1"); got != "10 11 12" {
		t.Errorf("more like an adult show: %s, want all three", got)
	}
	if err := h.store.SetSetting(ctx, "home.adult_picks", "true"); err != nil {
		t.Fatal(err)
	}
	if got := listed("/api/home/sequels"); got != "2 3" {
		t.Errorf("sequels with adult titles allowed: %s, want 2 and 3", got)
	}
}

func TestSequelsMissedAreOutNow(t *testing.T) {
	h := newHarness(t, config.Config{}, func(w http.ResponseWriter, r *http.Request) {
		body, _ := io.ReadAll(r.Body)
		fakeShows(w, body, map[int]string{2: "FINISHED", 3: "NOT_YET_RELEASED"})
	})
	seedList(t, h, map[int][2]any{1: {"COMPLETED", 0}})
	if err := h.store.SaveRelations(context.Background(), []int{1},
		[]store.Relation{{AnimeID: 1, RelatedID: 2, Kind: "SEQUEL"}, {AnimeID: 1, RelatedID: 3, Kind: "SEQUEL"}}); err != nil {
		t.Fatal(err)
	}
	code, body := h.call(t, "GET", "/api/home/sequels", "")
	items, _ := body["items"].([]any)
	if code != http.StatusOK || len(items) != 1 || items[0].(map[string]any)["id"] != float64(2) {
		t.Fatalf("sequels: %d %v, want only 2", code, items)
	}
}
