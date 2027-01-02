package server

import (
	"io"
	"log/slog"
	"net/http"
	"strconv"
	"strings"
	"testing"
	"time"

	"yoru/internal/config"
	"yoru/internal/indexer"
	"yoru/internal/library"
)

func TestGroupByDayEmitsExactlyOneTabPerDay(t *testing.T) {
	const offset = 120
	start := midnightIn(time.Now(), zoneFor(offset)).Unix()

	days := groupByDayIn(nil, zoneFor(offset), start, 7)
	if len(days) != 7 {
		t.Fatalf("got %d days, want 7", len(days))
	}

	seen := map[string]bool{}
	for _, d := range days {
		if seen[d.Weekday] {
			t.Fatalf("weekday %s appears twice", d.Weekday)
		}
		seen[d.Weekday] = true
		if d.Items == nil {
			t.Errorf("%s has nil items; the frontend maps over this", d.Date)
		}
	}
}

func TestGroupByDayFlagsToday(t *testing.T) {
	const offset = -300
	start := midnightIn(time.Now(), zoneFor(offset)).Unix()

	days := groupByDayIn(nil, zoneFor(offset), start, 7)
	if !days[0].Today {
		t.Error("a window starting at local midnight should open on today")
	}
	for _, d := range days[1:] {
		if d.Today {
			t.Fatalf("%s also claims to be today", d.Date)
		}
	}
}

func TestGroupByDaySplitsLateNightBroadcastFromItsJSTDay(t *testing.T) {
	const offset = -300

	airing := time.Date(2026, 8, 11, 1, 30, 0, 0, jst)
	item := scheduleItem{
		AnimeID:    1,
		Episode:    6,
		AiringAt:   int(airing.Unix()),
		JSTWeekday: airing.In(jst).Format("Monday"),
	}

	start := midnightIn(airing, zoneFor(offset)).Unix()
	days := groupByDayIn([]scheduleItem{item}, zoneFor(offset), start, 2)

	if days[0].Weekday != "Monday" {
		t.Fatalf("viewer weekday = %s, want Monday", days[0].Weekday)
	}
	if len(days[0].Items) != 1 {
		t.Fatalf("episode landed on %d items for Monday", len(days[0].Items))
	}
	if got := days[0].Items[0].JSTWeekday; got != "Tuesday" {
		t.Errorf("jstWeekday = %s, want Tuesday", got)
	}
	if len(days[1].Items) != 0 {
		t.Error("episode counted twice")
	}
}

func TestGroupByDayIgnoresOutOfWindowItems(t *testing.T) {
	const offset = 0
	start := midnightIn(time.Now(), zoneFor(offset)).Unix()

	items := []scheduleItem{
		{AnimeID: 1, AiringAt: int(start - 3600)},
		{AnimeID: 2, AiringAt: int(start + 3*24*3600)},
		{AnimeID: 3, AiringAt: int(start + 30*24*3600)},
	}

	days := groupByDayIn(items, zoneFor(offset), start, 7)
	total := 0
	for _, d := range days {
		total += len(d.Items)
	}
	if total != 1 {
		t.Fatalf("kept %d items, want only the in-window one", total)
	}
	if days[3].Items[0].AnimeID != 2 {
		t.Errorf("item landed on the wrong day")
	}
}

func TestMidnightSnapsToLocalDayStart(t *testing.T) {
	at := time.Date(2026, 8, 11, 0, 30, 0, 0, time.UTC)

	got := midnightIn(at, zoneFor(-300))
	if got.Format("2006-01-02 15:04") != "2026-08-10 00:00" {
		t.Fatalf("midnight = %s", got.Format("2006-01-02 15:04"))
	}
	if got.After(at) {
		t.Error("midnight must not land in the future")
	}
}

func TestScheduleCountsOnlyWhatYouAreBehindOn(t *testing.T) {
	now := time.Now()
	entry := func(id, episode int, at time.Time) string {
		n := strconv.Itoa(id)
		return `{"id":` + n + strconv.Itoa(episode) + `,"episode":` + strconv.Itoa(episode) + `,"airingAt":` + strconv.FormatInt(at.Unix(), 10) +
			`,"mediaId":` + n + `,"media":{"id":` + n + `,"title":{"romaji":"Show ` + n + `"}}}`
	}
	h := newHarness(t, config.Config{}, func(w http.ResponseWriter, r *http.Request) {
		body, _ := io.ReadAll(r.Body)
		if strings.Contains(string(body), "airingSchedules") {
			io.WriteString(w, `{"data":{"Page":{"pageInfo":{"hasNextPage":false},"airingSchedules":[`+
				entry(31, 9, now)+`,`+entry(32, 9, now)+`,`+entry(33, 1, now.Add(time.Hour))+`,`+entry(33, 2, now.Add(time.Hour))+`,`+entry(33, 12, now.Add(time.Hour))+`]}}}`)
			return
		}
		fakeShows(w, body, map[int]string{})
	})
	seedList(t, h, map[int][2]any{31: {"CURRENT", 0}, 32: {"DROPPED", 0}, 33: {"CURRENT", 0}})
	if _, err := h.db.W.Exec(`UPDATE list_entry SET progress = 3 WHERE anime_id IN (31, 32)`); err != nil {
		t.Fatal(err)
	}

	from := "&start=" + strconv.FormatInt(now.Add(-time.Hour).Unix(), 10)
	_, body := h.call(t, "GET", "/api/schedule?days=1"+from, "")
	seen := 0
	for _, it := range body["items"].([]any) {
		row := it.(map[string]any)
		id, episode := int(row["animeId"].(float64)), int(row["episode"].(float64))
		behind, _ := row["behind"].(float64)
		seen++
		if want := map[int]float64{31: 5}[id]; behind != want {
			t.Errorf("show %d episode %d: %v behind, want %v", id, episode, behind, want)
		}
		if row["onList"] == true && id == 32 {
			t.Error("a dropped show counts as one of yours")
		}
	}
	if seen != 5 {
		t.Fatalf("%d rows, want 5: %v", seen, body)
	}
	_, body = h.call(t, "GET", "/api/schedule?days=1&mine=true"+from, "")
	for _, it := range body["items"].([]any) {
		if it.(map[string]any)["animeId"] == float64(32) {
			t.Error("a dropped show is under Only my list")
		}
	}
}

func TestScheduleSaysWhenThereIsNoSiteToSearch(t *testing.T) {
	aired, next := time.Now().Add(-time.Hour), time.Now().Add(6*24*time.Hour)
	h := newHarness(t, config.Config{}, func(w http.ResponseWriter, r *http.Request) {
		body, _ := io.ReadAll(r.Body)
		if strings.Contains(string(body), "airingSchedules") {
			io.WriteString(w, `{"data":{"Page":{"pageInfo":{"hasNextPage":false},"airingSchedules":[{"id":1,"episode":5,"airingAt":`+
				strconv.FormatInt(aired.Unix(), 10)+`,"mediaId":7,"media":{"id":7,"status":"RELEASING","episodes":12,"title":{"romaji":"Show"},"nextAiringEpisode":{"episode":6,"airingAt":`+
				strconv.FormatInt(next.Unix(), 10)+`}}}]}}}`)
			return
		}
		fakeShows(w, body, map[int]string{})
	})
	airingShow(t, h, 6, next)
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	h.server.watcher = library.NewWatcher(h.store, library.NewFinder(h.store, h.indexer, log), log)
	h.server.sites = indexer.NewSites()
	h.server.sites.Set([]indexer.Site{{Type: indexer.KindNyaa, URL: "http://127.0.0.1:1"}})
	row := func() map[string]any {
		_, body := h.call(t, "GET", "/api/schedule?days=1&start="+strconv.FormatInt(aired.Add(-time.Hour).Unix(), 10), "")
		return body["items"].([]any)[0].(map[string]any)
	}
	if got := row(); got["watch"] != true || got["noSites"] != nil {
		t.Errorf("with a site: %v", got)
	}
	h.server.sites.Set(nil)
	if got := row(); got["watch"] != true || got["noSites"] != true {
		t.Errorf("without a site: %v", got)
	}
}

func TestScheduleLeavesOutAdultShowsNotOnTheList(t *testing.T) {
	at := strconv.FormatInt(time.Now().Add(-time.Hour).Unix(), 10)
	entry := func(id int, adult bool) string {
		n := strconv.Itoa(id)
		return `{"id":` + n + `,"episode":1,"airingAt":` + at + `,"mediaId":` + n +
			`,"media":{"id":` + n + `,"isAdult":` + strconv.FormatBool(adult) + `,"title":{"romaji":"Show ` + n + `"}}}`
	}
	h := newHarness(t, config.Config{}, func(w http.ResponseWriter, r *http.Request) {
		body, _ := io.ReadAll(r.Body)
		if strings.Contains(string(body), "airingSchedules") {
			io.WriteString(w, `{"data":{"Page":{"pageInfo":{"hasNextPage":false},"airingSchedules":[`+
				entry(21, false)+`,`+entry(22, true)+`,`+entry(23, true)+`]}}}`)
			return
		}
		fakeShows(w, body, map[int]string{})
	})
	seedList(t, h, map[int][2]any{23: {"CURRENT", 0}})

	code, body := h.call(t, "GET", "/api/schedule?days=1", "")
	shown := map[int]bool{}
	for _, it := range body["items"].([]any) {
		shown[int(it.(map[string]any)["animeId"].(float64))] = true
	}
	if code != http.StatusOK || !shown[21] || shown[22] || !shown[23] {
		t.Fatalf("schedule: %d %v, want 21 and 23 (adult, on the list), never 22", code, shown)
	}
}
