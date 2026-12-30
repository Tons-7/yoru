package server

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"strings"
	"testing"
	"time"

	"yoru/internal/config"
	"yoru/internal/store"
)

const answersFile = "testdata/answers-before.json"

var plainRoutes = []string{
	"/api/library?perPage=50",
	"/api/library?fav=1&sort=title",
	"/api/library?status=CURRENT&sort=watched&format=TV",
	"/api/library/counts",
	"/api/continue",
	"/api/history",
	"/api/upnext",
	"/api/upnext/after?id=101&episode=5",
	"/api/search/local?q=show",
	"/api/episodes?id=101",
	"/api/episodes?id=102",
	"/api/anime/101",
	"/api/anime/101/card",
	"/api/anime/102/card",
	"/api/discover?sort=trending",
	"/api/browse?genre=Action",
	"/api/schedule?tz=0&days=7",
	"/api/schedule?days=7",
	"/api/home/sequels",
	"/api/recommend?anime=101",
	"/api/prefs",
	"/api/prefs?anime=101",
	"/api/notifications",
	"/api/alerts",
	"/api/downloads",
	"/api/download/queue",
}

func madeUpMedia(id int) string {
	n := fmt.Sprint(id)
	return `{"id":` + n + `,"idMal":` + n + `0,"type":"ANIME","status":"RELEASING","format":"TV","episodes":12,"duration":24,
		"title":{"romaji":"Show ` + n + `","english":"English ` + n + `","native":"ショー` + n + `"},"synonyms":["Other ` + n + `"],
		"season":"FALL","seasonYear":2026,"averageScore":80,"popularity":900,"genres":["Action","Drama"],"description":"About it.",
		"bannerImage":"https://s4.anilist.co/banner/` + n + `.jpg",
		"coverImage":{"extraLarge":"https://s4.anilist.co/xl/` + n + `.jpg","large":"https://s4.anilist.co/l/` + n + `.jpg",
		"medium":"https://s4.anilist.co/m/` + n + `.jpg","color":"#123456"},
		"startDate":{"year":2026,"month":10,"day":3},"studios":{"nodes":[{"id":5,"name":"Studio Five"}]}}`
}

func madeUpAniList(w http.ResponseWriter, r *http.Request) {
	body, _ := io.ReadAll(r.Body)
	today := time.Now().Truncate(24 * time.Hour)
	first, air := today.Add(time.Second).Unix(), today.Add(36*time.Hour).Unix()
	var asked struct {
		Variables struct {
			Start int64 `json:"start"`
			End   int64 `json:"end"`
		} `json:"variables"`
	}
	json.Unmarshal(body, &asked)
	var aired []string
	for i, at := range []int64{first, air} {
		if strings.Contains(string(body), "airingSchedules") && at > asked.Variables.Start && at < asked.Variables.End {
			aired = append(aired, fmt.Sprintf(`{"id":%d,"episode":%d,"airingAt":%d,"mediaId":101,"media":%s}`, i+1, 6+i, at, madeUpMedia(101)))
		}
	}
	media := []string{madeUpMedia(101), madeUpMedia(104), madeUpMedia(105)}
	io.WriteString(w, `{"data":{"Page":{"pageInfo":{"hasNextPage":false,"total":3},"media":[`+strings.Join(media, ",")+
		`],"airingSchedules":[`+strings.Join(aired, ",")+`]},"Media":`+madeUpMedia(101)+`}}`)
}

func madeUpShows() []store.Anime {
	text := func(s string) *string { return &s }
	num := func(n int) *int { return &n }
	show := func(id int, format, status string, episodes, year int) store.Anime {
		n := fmt.Sprint(id)
		return store.Anime{
			ID: id, MalID: num(id * 10), Romaji: "Show " + n, English: text("English " + n), Native: text("ショー" + n),
			Synonyms: `["Other ` + n + `"]`, Format: &format, Status: &status, Episodes: num(episodes), Duration: num(24),
			Season: text("FALL"), SeasonYear: num(year), Cover: text("https://s4.anilist.co/l/" + n + ".jpg"),
			CoverMedium: text("https://s4.anilist.co/m/" + n + ".jpg"), CoverColor: text("#abcdef"),
			Banner: text("https://s4.anilist.co/banner/" + n + ".jpg"), AverageScore: num(77), Popularity: num(500),
			Genres: `["Action","Drama"]`, Studios: `["Studio Five"]`, StartDate: "2026-10-03", EndDate: "2026-12-20",
		}
	}
	airing := show(101, "TV", "RELEASING", 12, 2026)
	soon := int(time.Now().Truncate(24 * time.Hour).Add(36 * time.Hour).Unix())
	airing.NextEpisode, airing.NextAiringAt = num(7), &soon
	bare := show(103, "OVA", "FINISHED", 2, 2019)
	bare.Banner, bare.English, bare.Cover = nil, nil, nil
	return []store.Anime{airing, show(102, "TV", "FINISHED", 24, 2020), bare, show(104, "MOVIE", "FINISHED", 1, 2021)}
}

func madeUpServer(t *testing.T) *harness {
	t.Helper()
	h := newHarness(t, config.Config{}, madeUpAniList)
	ctx := context.Background()
	status := func(s string) *string { return &s }
	entries := []store.Entry{
		{ID: 11, AnimeID: 101, Status: status("CURRENT"), Progress: 4, Score: 80, UpdatedAt: 1_700_000_300},
		{ID: 12, AnimeID: 102, Status: status("COMPLETED"), Progress: 24, Score: 90, Repeat: 1, UpdatedAt: 1_700_000_200},
		{ID: 13, AnimeID: 103, Status: status("PLANNING"), UpdatedAt: 1_700_000_100},
	}
	if _, err := h.store.ImportList(ctx, madeUpShows(), entries, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	statements := []string{
		`INSERT INTO torrent (info_hash, name, state, added_at, total_bytes) VALUES
		 ('aa', '[Group] Show 101 - 05 (1080p)', 'live', 1700000000, 1000), ('bb', '[Group] Show 101 - 06 (1080p)', 'live', 1700000001, 1000)`,
		`INSERT INTO torrent_file (info_hash, file_index, path, size_bytes, anime_id, ep_key, selected) VALUES
		 ('aa', 0, 'a.mkv', 1000, 101, '5', 1), ('bb', 0, 'b.mkv', 1000, 101, '6', 1)`,
		`INSERT INTO cache_entry (info_hash, file_index, bytes_on_disk, complete, last_played_at) VALUES
		 ('aa', 0, 1000, 1, 1700000000), ('bb', 0, 100, 0, 1700000000)`,
		`INSERT INTO local_file (path, size, modified, anime_id, episode, scanned_at) VALUES ('x.mkv', 5, 5, 102, 3, 1700000000)`,
		`INSERT INTO playback (anime_id, ep_key, position_s, duration_s, watched, last_played_at) VALUES
		 (101, '5', 600, 1400, 0, 1700000400), (102, '24', 0, 1400, 1, 1700000100)`,
		`INSERT INTO up_next (anime_id, episode, show_pos, added_at) VALUES (101, 5, 1, 1), (101, 6, 1, 1), (104, 1, 2, 1)`,
		`INSERT INTO user_anime (anime_id, favourite, updated_at) VALUES (102, 1, 1700000000), (104, 1, 1700000001)`,
		`INSERT INTO notified_release (info_hash, anime_id, episode, created_at) VALUES ('cc', 101, 7, 1700000000)`,
		`INSERT INTO download_queue (anime_id, ep_key, episode, state, queued_at) VALUES (102, '4', 4, 'pending', 1700000000)`,
		`INSERT INTO follow (anime_id, created_at) VALUES (101, 1700000000)`,
		`INSERT INTO notification (kind, anime_id, episode, title, created_at) VALUES ('release', 101, 6, 'Episode 6', 1700000000)`,
		`INSERT INTO filler (mal_id, number, kind, source) VALUES (1010, 8, 'filler', 'anifiller')`,
		`INSERT INTO episode (anime_id, ep_key, number, is_special, title_en, still_url, air_date, runtime) VALUES
		 (101, '5', 5, 0, 'Five', 'https://artworks.thetvdb.com/5.jpg', 1700000000, 24),
		 (101, '6', 6, 0, 'Six', NULL, 1700000000, 24), (101, '7', 7, 0, 'Seven', NULL, 1700000000, 24),
		 (101, '8', 8, 0, 'Eight', NULL, 1700000000, 24), (102, '3', 3, 0, 'Three', NULL, 1600000000, 24),
		 (102, '4', 4, 0, 'Four', NULL, 1600000000, 24), (102, '5', 5, 0, 'Five', NULL, 1600000000, 24)`,
	}
	for _, q := range statements {
		if _, err := h.db.W.ExecContext(ctx, q); err != nil {
			t.Fatalf("%s: %v", q, err)
		}
	}
	return h
}

var clockKeys = map[string]bool{"date": true, "weekday": true, "jstWeekday": true, "season": true, "today": true}

func steady(key string, v any) any {
	switch v := v.(type) {
	case map[string]any:
		if key == "season" {
			return "clock"
		}
		for k, inner := range v {
			v[k] = steady(k, inner)
		}
		return v
	case []any:
		for i := range v {
			v[i] = steady("", v[i])
		}
		return v
	case float64:
		if v > 1_750_000_000 {
			return "clock"
		}
	case string, bool:
		if clockKeys[key] {
			return "clock"
		}
	}
	return v
}

func answersNow(t *testing.T) map[string]any {
	t.Helper()
	h := madeUpServer(t)
	out := map[string]any{}
	for _, route := range plainRoutes {
		req := httptest.NewRequest("GET", route, nil)
		req.RemoteAddr, req.Host = "127.0.0.1:12345", "127.0.0.1:4321"
		rec := httptest.NewRecorder()
		h.handler.ServeHTTP(rec, req)
		var body any
		if err := json.Unmarshal(rec.Body.Bytes(), &body); err != nil {
			t.Fatalf("%s: %d %q", route, rec.Code, rec.Body.String())
		}
		out[route] = map[string]any{"status": float64(rec.Code), "body": steady("", body)}
	}
	return out
}

func missingFrom(path string, before, now any) []string {
	switch before := before.(type) {
	case map[string]any:
		have, ok := now.(map[string]any)
		if !ok {
			return []string{path + " is no longer an object"}
		}
		var out []string
		for k, v := range before {
			inner, ok := have[k]
			if !ok {
				out = append(out, path+"."+k+" is gone")
				continue
			}
			out = append(out, missingFrom(path+"."+k, v, inner)...)
		}
		return out
	case []any:
		have, ok := now.([]any)
		if !ok || len(have) != len(before) {
			return []string{fmt.Sprintf("%s had %d items, now %v", path, len(before), now)}
		}
		var out []string
		for i := range before {
			out = append(out, missingFrom(fmt.Sprintf("%s[%d]", path, i), before[i], have[i])...)
		}
		return out
	}
	if before != now {
		return []string{fmt.Sprintf("%s was %v, now %v", path, before, now)}
	}
	return nil
}

func TestAnswersOnlyGainedFields(t *testing.T) {
	raw, err := os.ReadFile(answersFile)
	if err != nil {
		t.Fatal(err)
	}
	var before map[string]any
	if err := json.Unmarshal(raw, &before); err != nil {
		t.Fatal(err)
	}
	if len(before) != len(plainRoutes) {
		t.Fatalf("%d saved answers for %d routes", len(before), len(plainRoutes))
	}
	for _, line := range missingFrom("", before, answersNow(t)) {
		t.Error(line)
	}
}
