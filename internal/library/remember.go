package library

import (
	"context"
	"encoding/json"
	"fmt"
	"slices"
	"sync"
	"time"

	"yoru/internal/anilist"
	"yoru/internal/store"
)

const rememberEvery = 10 * time.Minute

type recentIDs struct {
	mu   sync.Mutex
	seen map[int]time.Time
}

func (r *recentIDs) fresh(media []anilist.Media, now time.Time) []anilist.Media {
	r.mu.Lock()
	defer r.mu.Unlock()
	if r.seen == nil || len(r.seen) > 5000 {
		r.seen = map[int]time.Time{}
	}
	var out []anilist.Media
	for _, m := range media {
		if m.ID <= 0 || now.Sub(r.seen[m.ID]) < rememberEvery {
			continue
		}
		r.seen[m.ID] = now
		out = append(out, m)
	}
	return out
}

func (r *recentIDs) note(ids []int, now time.Time) {
	r.mu.Lock()
	defer r.mu.Unlock()
	if r.seen == nil {
		r.seen = map[int]time.Time{}
	}
	for _, id := range ids {
		r.seen[id] = now
	}
}

func (i *Importer) Remember(ctx context.Context, media []anilist.Media) {
	if anilist.UsedSaved(ctx) {
		return
	}
	media = i.recent.fresh(media, time.Now())
	if len(media) == 0 {
		return
	}
	i.saving.Go(func() { i.remember(context.WithoutCancel(ctx), media) })
}

func (i *Importer) Wait() { i.saving.Wait() }

func (i *Importer) remember(ctx context.Context, media []anilist.Media) {
	if _, err := i.Save(ctx, media); err != nil {
		i.log.Warn("remember anime", "count", len(media), "err", err)
		return
	}

	ids := make([]int, len(media))
	entries := make([]store.CorpusEntry, len(media))
	for n, m := range media {
		ids[n] = m.ID
		entries[n] = mediaToEntry(m)
	}
	added, err := i.store.NotInCorpus(ctx, ids)
	if err == nil {
		var recent []int
		for _, m := range media {
			if slices.Contains(added, m.ID) && recentlyMade(m) {
				recent = append(recent, m.ID)
			}
		}
		err = i.store.QueueSeasonCheck(ctx, recent)
	}
	if err == nil {
		_, err = i.store.SaveCorpus(ctx, entries)
	}
	if err == nil {
		err = i.store.Revive(ctx, ids)
	}
	if err != nil {
		i.log.Warn("remember corpus", "count", len(media), "err", err)
		return
	}
	if len(added) > 0 && i.OnNewTitles != nil {
		i.log.Info("new anime seen", "count", len(added))
		i.OnNewTitles()
	}
}

func (i *Importer) Refresh(ctx context.Context, limit int) (int, error) {
	ids, err := i.store.StaleAiring(ctx, time.Now(), limit)
	if err != nil || len(ids) == 0 {
		return 0, err
	}
	return i.Hydrate(anilist.Fresh(ctx), ids)
}

const (
	FinishedFreshFor = 7 * 24 * time.Hour
	AiringFreshFor   = 10 * time.Minute
	UpcomingFreshFor = 6 * time.Hour
)

func (i *Importer) Kept(ctx context.Context, id int) (m anilist.Media, at time.Time, fresh, ok bool) {
	k, ok := i.store.KeptMedia(ctx, id)
	if !ok {
		return anilist.Media{}, time.Time{}, false, false
	}
	if err := json.Unmarshal([]byte(k.Media), &m); err != nil || m.ID != id {
		return anilist.Media{}, time.Time{}, false, false
	}
	now := time.Now()
	if m.NextAiring != nil {
		if m.NextAiring.TimeUntilAiring = m.NextAiring.AiringAt - int(now.Unix()); m.NextAiring.TimeUntilAiring <= 0 {
			m.NextAiring = nil
		}
	}
	age := now.Sub(k.SyncedAt)
	switch k.Status {
	case "FINISHED", "CANCELLED":
		fresh = age < FinishedFreshFor
	case "RELEASING":
		aired := k.NextAiringAt > 0 && k.NextAiringAt <= now.Unix()
		fresh = age < AiringFreshFor && !aired
	default:
		fresh = age < AiringFreshFor || age < UpcomingFreshFor && !begun(m.StartDate, now)
	}
	return m, k.SyncedAt, fresh && age > -time.Minute, true
}

var japan = time.FixedZone("JST", 9*3600)

func begun(d anilist.FuzzyDate, now time.Time) bool {
	return d.Year != nil && d.Month != nil && d.Day != nil &&
		!now.Before(time.Date(*d.Year, time.Month(*d.Month), *d.Day, 0, 0, 0, 0, japan))
}

func FromRecord(a store.Anime) anilist.Media {
	m := anilist.Media{
		ID: a.ID, IDMal: a.MalID,
		Title:  anilist.Title{English: a.English, Native: a.Native},
		Format: a.Format, Status: a.Status, Episodes: a.Episodes, Duration: a.Duration,
		Season: a.Season, SeasonYear: a.SeasonYear, Description: a.Description, Source: a.Source,
		AverageScore: a.AverageScore, MeanScore: a.MeanScore,
		Popularity: a.Popularity, Favourites: a.Favourites,
		CountryOfOrigin: a.Country, IsAdult: a.IsAdult,
		CoverImage:  anilist.Cover{ExtraLarge: a.Cover, Large: a.Cover, Medium: a.CoverMedium, Color: a.CoverColor},
		BannerImage: a.Banner,
		StartDate:   parseDate(a.StartDate), EndDate: parseDate(a.EndDate),
	}
	if a.Romaji != "" {
		romaji := a.Romaji
		m.Title.Romaji = &romaji
	}
	_ = json.Unmarshal([]byte(a.Genres), &m.Genres)
	_ = json.Unmarshal([]byte(a.Synonyms), &m.Synonyms)
	_ = json.Unmarshal([]byte(a.Tags), &m.Tags)

	var studios []string
	_ = json.Unmarshal([]byte(a.Studios), &studios)
	for _, name := range studios {
		m.Studios.Nodes = append(m.Studios.Nodes, struct {
			ID   int    `json:"id"`
			Name string `json:"name"`
		}{Name: name})
	}
	if a.TrailerID != nil {
		m.Trailer = &anilist.Trailer{ID: a.TrailerID, Site: a.TrailerSite}
	}

	if a.NextEpisode != nil && a.NextAiringAt != nil && *a.NextAiringAt > int(time.Now().Unix()) {
		until := *a.NextAiringAt - int(time.Now().Unix())
		m.NextAiring = &anilist.Airing{
			Episode: *a.NextEpisode, AiringAt: *a.NextAiringAt, TimeUntilAiring: until,
		}
	}
	return m
}

func parseDate(s string) anilist.FuzzyDate {
	var y, mo, d int
	if n, _ := fmt.Sscanf(s, "%d-%d-%d", &y, &mo, &d); n == 0 || y == 0 {
		return anilist.FuzzyDate{}
	}
	out := anilist.FuzzyDate{Year: &y}
	if mo > 0 {
		out.Month = &mo
	}
	if d > 0 {
		out.Day = &d
	}
	return out
}
