package server

import (
	"cmp"
	"context"
	"errors"
	"maps"
	"net/http"
	"slices"
	"strconv"
	"sync"
	"time"

	"yoru/internal/anilist"
	"yoru/internal/indexer"
	"yoru/internal/jobs"
	"yoru/internal/library"
	"yoru/internal/store"
)

func (s *Server) jobStatus(w http.ResponseWriter, r *http.Request) {
	if s.jobs == nil {
		send(w, http.StatusServiceUnavailable, map[string]any{"error": "scheduler unavailable"})
		return
	}
	send(w, http.StatusOK, map[string]any{"jobs": s.jobs.Status()})
}

func (s *Server) runJob(w http.ResponseWriter, r *http.Request) {
	if s.jobs == nil {
		send(w, http.StatusServiceUnavailable, map[string]any{"error": "scheduler unavailable"})
		return
	}
	err := s.jobs.Trigger(r.PathValue("name"))
	switch {
	case errors.Is(err, jobs.ErrRunning):
		send(w, http.StatusConflict, map[string]any{"error": "already running"})
	case err != nil:
		send(w, http.StatusBadRequest, map[string]any{"error": err.Error()})
	default:
		send(w, http.StatusAccepted, map[string]any{"started": r.PathValue("name")})
	}
}

type scheduleItem struct {
	AnimeID    int     `json:"animeId"`
	Episode    int     `json:"episode"`
	AiringAt   int     `json:"airingAt"`
	Title      string  `json:"title"`
	Romaji     string  `json:"romaji"`
	English    *string `json:"english,omitempty"`
	Cover      *string `json:"cover,omitempty"`
	CoverLarge *string `json:"coverLarge,omitempty"`
	Thumb      *string `json:"thumb,omitempty"`
	Colour     *string `json:"colour,omitempty"`
	Format     *string `json:"format,omitempty"`
	OnList     bool    `json:"onList"`
	Alerts     bool    `json:"alerts"`
	Progress   int     `json:"progress"`
	Behind     int     `json:"behind"`
	Watched    bool    `json:"watched"`
	Out        bool    `json:"out"`
	Watch      bool    `json:"watch,omitempty"`
	NoSites    bool    `json:"noSites,omitempty"`
	CheckedAt  int64   `json:"checkedAt,omitempty"`
	Position   float64 `json:"position,omitempty"`
	Duration   float64 `json:"duration,omitempty"`

	DelayedFrom int64 `json:"delayedFrom,omitempty"`

	JSTWeekday string `json:"jstWeekday"`

	Show *discoverItem `json:"show,omitempty"`

	State string     `json:"state"`
	Art   *store.Art `json:"art,omitempty"`
}

type scheduleDay struct {
	Date    string         `json:"date"`
	Weekday string         `json:"weekday"`
	Today   bool           `json:"today"`
	Items   []scheduleItem `json:"items"`
	Missing bool           `json:"missing,omitempty"`
}

var jst = time.FixedZone("JST", 9*3600)

func zoneFor(offsetMinutes int) *time.Location {
	return time.FixedZone("local", offsetMinutes*60)
}

func midnightIn(t time.Time, zone *time.Location) time.Time {
	local := t.In(zone)
	start := time.Date(local.Year(), local.Month(), local.Day(), 0, 0, 0, 0, zone)
	for start.Day() != local.Day() {
		start = start.Add(15 * time.Minute)
	}
	return start
}

func daysAfter(start int64, zone *time.Location, days int) time.Time {
	first := time.Unix(start, 0).In(zone)
	return time.Date(first.Year(), first.Month(), first.Day()+days, 12, 0, 0, 0, zone)
}

func scheduleZone(name string, offsetMinutes int) *time.Location {
	if name != "" {
		if loc, err := time.LoadLocation(name); err == nil {
			return loc
		}
	}
	return zoneFor(offsetMinutes)
}

func groupByDayIn(items []scheduleItem, zone *time.Location, start int64, count int) []scheduleDay {
	const most = 28
	count = min(max(count, 0), most)
	today := time.Now().In(zone).Format("2006-01-02")

	days := make([]scheduleDay, 0, most)
	index := map[string]int{}

	for i := range count {
		noon := daysAfter(start, zone, i)
		date := noon.Format("2006-01-02")
		index[date] = len(days)
		days = append(days, scheduleDay{
			Date:    date,
			Weekday: noon.Format("Monday"),
			Today:   date == today,
			Items:   []scheduleItem{},
		})
	}

	for _, item := range items {
		date := time.Unix(int64(item.AiringAt), 0).In(zone).Format("2006-01-02")
		if i, ok := index[date]; ok {
			days[i].Items = append(days[i].Items, item)
		}
	}
	return days
}

func markMissing(days []scheduleDay, failed [][2]int64, zone *time.Location, start int64) {
	for i := range days {
		from, to := midnightIn(daysAfter(start, zone, i), zone).Unix(), midnightIn(daysAfter(start, zone, i+1), zone).Unix()
		days[i].Missing = slices.ContainsFunc(failed, func(span [2]int64) bool { return span[0] < to && span[1] > from })
	}
}

const (
	scheduleFetches   = 4
	scheduleBlockDays = 4
)

func scheduleBlocks(start, end int64) [][2]int64 {
	const day = 24 * 3600
	const block = scheduleBlockDays * day
	var spans [][2]int64
	for from := start - start/day%scheduleBlockDays*day; from < end; from += block {
		spans = append(spans, [2]int64{from, from + block})
	}
	return spans
}

func (s *Server) scheduleDays(ctx context.Context, start, end int64) ([]anilist.ScheduleEntry, [][2]int64, error) {
	entries, failed, err := s.scheduleIn(ctx, scheduleBlocks(start, end))
	return slices.DeleteFunc(entries, func(e anilist.ScheduleEntry) bool {
		return int64(e.AiringAt) < start || int64(e.AiringAt) >= end
	}), failed, err
}

func (s *Server) scheduleIn(ctx context.Context, spans [][2]int64) ([]anilist.ScheduleEntry, [][2]int64, error) {
	parts := make([][]anilist.ScheduleEntry, len(spans))
	errs := make([]error, len(spans))
	slots := make(chan struct{}, scheduleFetches)
	var wg sync.WaitGroup
	for i, span := range spans {
		wg.Go(func() {
			slots <- struct{}{}
			defer func() { <-slots }()
			parts[i], errs[i] = s.anilist.Schedule(ctx, span[0]-1, span[1])
		})
	}
	wg.Wait()
	err := errors.Join(errs...)
	if err == nil {
		return slices.Concat(parts...), nil, nil
	}
	loaded := slices.ContainsFunc(errs, func(e error) bool { return e == nil })
	if !loaded || ctx.Err() != nil {
		return nil, nil, err
	}
	s.log.Warn("schedule days missing", "err", err)
	var failed [][2]int64
	for i, e := range errs {
		if e != nil {
			parts[i] = nil
			failed = append(failed, spans[i])
		}
	}
	return slices.Concat(parts...), failed, nil
}

func (s *Server) schedule(w http.ResponseWriter, r *http.Request) {
	q := r.URL.Query()

	days, _ := strconv.Atoi(q.Get("days"))
	if days <= 0 {
		days = 7
	}
	days = min(days, 28)

	offset, grouped := 0, false
	if raw := q.Get("tz"); raw != "" {
		if v, err := strconv.Atoi(raw); err == nil && v >= -1440 && v <= 1440 {
			offset, grouped = v, true
		}
	}

	start := time.Now().Add(-24 * time.Hour).Unix()
	if v, err := strconv.ParseInt(q.Get("start"), 10, 64); err == nil && v > 0 {
		start = v
	} else if grouped {
		start = time.Now().Unix()
	}
	zone := scheduleZone(q.Get("zone"), offset)
	if grouped {
		start = midnightIn(time.Unix(start, 0), zone).Unix()
	}
	end := time.Unix(start, 0).In(zone).AddDate(0, 0, days).Unix()
	if grouped {
		end = midnightIn(daysAfter(start, zone, days), zone).Unix()
	}

	entries, missing, err := s.scheduleDays(r.Context(), start, end)
	if err != nil {
		s.fail(w, "schedule", err)
		return
	}
	media := make([]anilist.Media, len(entries))
	for n, e := range entries {
		media[n] = e.Media
	}
	shows := s.decorate(r, media)

	delays, err := s.store.ShowDelays(r.Context())
	if err != nil {
		s.log.Warn("show delays", "err", err)
	}
	onList, err := s.store.ListEntries(r.Context())
	if err != nil {
		s.log.Warn("list entries", "err", err)
	}
	global, err := s.store.Prefs(r.Context(), 0)
	alertsOn := grouped && err == nil && global.String("notify.enabled") != "false"
	adultOK := err == nil && global.Bool("home.adult_picks")
	var alerts map[int]bool
	if alertsOn {
		ids := make([]int, 0, len(entries))
		for _, e := range entries {
			ids = append(ids, e.MediaID)
		}
		if alerts, err = s.store.FollowsOf(r.Context(), ids); err != nil {
			s.log.Warn("alerts of the schedule", "err", err)
		}
	}

	mineOnly := q.Get("mine") == "true"
	titles := s.store.TitleMode(r.Context(), 0)
	items := make([]scheduleItem, 0, len(entries))
	coverage, noSites := map[int]library.Coverage{}, s.sites == nil || !indexer.Configured(s.sites.General())
	if s.watcher != nil {
		coverage = s.watcher.Coverage(r.Context())
	}
	known, listedIDs := map[int]bool{}, map[int]bool{}
	for _, e := range entries {
		_, listed := onList[e.MediaID]
		_, watching := coverage[e.MediaID]
		if listed || watching {
			known[e.MediaID] = true
		}
		if listed {
			listedIDs[e.MediaID] = true
		}
	}
	ready, err := s.store.ReadyEpisodes(r.Context(), slices.Collect(maps.Keys(known)))
	if err != nil {
		s.log.Warn("ready episodes", "err", err)
	}
	resume, err := s.store.ResumePoints(r.Context(), slices.Collect(maps.Keys(listedIDs)))
	if err != nil {
		s.log.Warn("resume points", "err", err)
	}
	refs := make([][2]int, len(entries))
	for n, e := range entries {
		refs[n] = [2]int{e.MediaID, e.Episode}
	}
	states, err := s.store.EpisodeStates(r.Context(), refs)
	if err != nil {
		s.log.Warn("episode states", "err", err)
	}
	now := time.Now().Unix()
	upcoming := map[int]int{}
	for _, e := range entries {
		if first, ok := upcoming[e.MediaID]; int64(e.AiringAt) > now && (!ok || e.Episode < first) {
			upcoming[e.MediaID] = e.Episode
		}
	}

	for n, e := range entries {
		entry, listed := onList[e.MediaID]
		progress, mine := entry.Progress, listed && entry.Status != "DROPPED"
		if mineOnly && !mine || e.Media.IsAdult && !listed && !adultOK {
			continue
		}

		item := scheduleItem{
			AnimeID:    e.MediaID,
			Episode:    e.Episode,
			AiringAt:   e.AiringAt,
			English:    e.Media.Title.English,
			Cover:      e.Media.CoverImage.Large,
			CoverLarge: e.Media.CoverImage.ExtraLarge,
			Thumb:      e.Media.CoverImage.Medium,
			Colour:     e.Media.CoverImage.Color,
			Format:     e.Media.Format,
			OnList:     mine,
			Alerts:     alerts[e.MediaID],
			Progress:   progress,
			Show:       &shows[n],
			State:      cmp.Or(states[refs[n]], store.StateNone),
			Art:        shows[n].Art,
		}
		if e.Media.Title.Romaji != nil {
			item.Romaji = *e.Media.Title.Romaji
		}
		item.Title = store.PickTitle(titles, item.Romaji, item.English)
		item.JSTWeekday = time.Unix(int64(e.AiringAt), 0).In(jst).Format("Monday")

		if mine {
			reached := e.Episode
			if first, ok := upcoming[e.MediaID]; ok {
				reached = min(reached, first)
			}
			item.Behind = max(reached-1-progress, 0)
		}
		item.Watched = listed && progress >= e.Episode
		key := [2]int{e.MediaID, e.Episode}
		if !item.Watched {
			aired := int64(e.AiringAt) <= now
			item.Out = aired && ready[key]
			if c, ok := coverage[e.MediaID]; ok && !item.Out && aired && s.watcher.LooksFor(r.Context(), e.MediaID, e.Episode, c) {
				item.Watch, item.NoSites = true, noSites && !e.Media.IsAdult
				if at, ok := s.watcher.CheckedAt(e.MediaID, e.Episode); ok {
					item.CheckedAt = at.Unix()
				}
			}
			if p, ok := resume[key]; ok {
				item.Position, item.Duration = p[0], p[1]
			}
		}
		if d, ok := delays[e.MediaID]; ok && d.Episode == e.Episode {
			item.DelayedFrom = d.WasAt
		}

		items = append(items, item)
	}

	body := map[string]any{
		"items": items,
		"count": len(items),
		"start": start,
		"end":   end,
	}
	if len(missing) > 0 {
		body["partial"] = true
	}

	if grouped {
		byDay := groupByDayIn(items, zone, start, days)
		markMissing(byDay, missing, zone, start)
		body["days"] = byDay
	}
	send(w, http.StatusOK, body)
}
