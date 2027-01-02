package server

import (
	"encoding/json"
	"io"
	"net/http"
	"slices"
	"strconv"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"yoru/internal/config"
)

func scheduleBlockStart() int64 {
	const day = 24 * 3600
	today := time.Now().Unix() / day
	return (today - today%scheduleBlockDays) * day
}

func TestScheduleBlocksStayTheSameFromDayToDay(t *testing.T) {
	const day = 24 * 3600
	first := scheduleBlockStart()
	for late := range int64(scheduleBlockDays) {
		start := first + late*day
		blocks := scheduleBlocks(start, start+7*day)
		if blocks[0] != [2]int64{first, first + scheduleBlockDays*day} {
			t.Errorf("%d days later the first block is %v, want it to start at %d", late, blocks[0], first)
		}
		if last := blocks[len(blocks)-1]; last[1] < start+7*day || len(blocks) > 3 {
			t.Errorf("%d days later a week is %v", late, blocks)
		}
	}
}

func TestScheduleAsksAniListOnceForSeveralDaysAndKeepsMidnightEpisodes(t *testing.T) {
	const day = 24 * 3600
	start := scheduleBlockStart() + day
	outside := []int64{start - 1, start + 7*day}
	wanted := []int64{start, start + 3600, start + day, start + 3*day - 1, start + 3*day, start + 7*day - 1}
	airings := append(outside, wanted...)
	var asked atomic.Int32
	h := newHarness(t, config.Config{}, func(w http.ResponseWriter, r *http.Request) {
		body, _ := io.ReadAll(r.Body)
		if !strings.Contains(string(body), "airingSchedules") {
			fakeShows(w, body, map[int]string{})
			return
		}
		asked.Add(1)
		var q struct {
			Variables struct{ Start, End int64 } `json:"variables"`
		}
		json.Unmarshal(body, &q)
		var found []string
		for i, at := range airings {
			if at > q.Variables.Start && at < q.Variables.End {
				n := strconv.Itoa(i + 1)
				found = append(found, `{"id":`+n+`,"episode":1,"airingAt":`+strconv.FormatInt(at, 10)+`,"mediaId":`+n+
					`,"media":{"id":`+n+`,"title":{"romaji":"Show `+n+`"}}}`)
			}
		}
		io.WriteString(w, `{"data":{"Page":{"pageInfo":{"hasNextPage":false},"airingSchedules":[`+strings.Join(found, ",")+`]}}}`)
	})

	code, body := h.call(t, "GET", "/api/schedule?tz=0&days=7&start="+strconv.FormatInt(start, 10), "")
	if code != http.StatusOK {
		t.Fatalf("schedule answered %d: %v", code, body)
	}
	var got []int64
	for _, it := range body["items"].([]any) {
		got = append(got, int64(it.(map[string]any)["airingAt"].(float64)))
	}
	if !slices.Equal(got, wanted) {
		t.Fatalf("got %v, want each of the week's episodes once, in order: %v", got, wanted)
	}
	if n := asked.Load(); n != 2 {
		t.Errorf("AniList was asked %d times for a week, want 2", n)
	}
}
