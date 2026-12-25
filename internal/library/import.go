package library

import (
	"context"
	"encoding/json"
	"errors"
	"log/slog"
	"slices"
	"sync"
	"time"

	"yoru/internal/anilist"
	"yoru/internal/store"
)

type Importer struct {
	store  *store.Store
	al     *anilist.Client
	log    *slog.Logger
	recent recentIDs
	saving sync.WaitGroup

	removed removals

	OnNewTitles func()
}

type removals struct {
	mu sync.Mutex
	at map[int]time.Time
}

func (r *removals) note(animeID int) {
	r.mu.Lock()
	defer r.mu.Unlock()
	if r.at == nil {
		r.at = map[int]time.Time{}
	}
	r.at[animeID] = time.Now()
}

func (r *removals) since(animeID int, asked time.Time) bool {
	at, ok := r.at[animeID]
	return ok && !at.Before(asked)
}

func NewImporter(s *store.Store, al *anilist.Client, log *slog.Logger) *Importer {
	return &Importer{store: s, al: al, log: log}
}

func (i *Importer) Run(ctx context.Context, userID int, mode store.ImportMode) (store.ImportResult, error) {
	asked := time.Now()
	entries, err := i.al.List(ctx, userID)
	if errors.Is(err, anilist.ErrIncomplete) {
		if mode == store.ImportReplace {
			return store.ImportResult{}, errors.New("AniList sent only part of your list, so nothing was replaced. Try again later.")
		}
		err = nil
	}
	if err != nil {
		return store.ImportResult{}, err
	}

	if anilist.UsedSaved(ctx) {
		return store.ImportResult{}, errors.New("AniList isn't answering; the list wasn't imported")
	}
	return i.take(ctx, entries, mode, asked)
}

func (i *Importer) take(ctx context.Context, entries []anilist.ListEntry, mode store.ImportMode, asked time.Time) (store.ImportResult, error) {
	anime := make([]store.Anime, 0, len(entries))
	rows := make([]store.Entry, 0, len(entries))
	i.removed.mu.Lock()
	defer i.removed.mu.Unlock()
	for _, e := range entries {
		if i.removed.since(e.MediaID, asked) {
			continue
		}
		anime = append(anime, toAnime(e.Media))
		rows = append(rows, toEntry(e))
	}

	res, err := i.store.ImportList(ctx, anime, rows, mode)
	if err != nil {
		return store.ImportResult{}, err
	}
	i.checked(ctx, anime)
	i.log.Info("list imported", "mode", mode, "entries", res.Entries, "removed", res.Removed)
	return res, nil
}

func (i *Importer) Hydrate(ctx context.Context, ids []int) (int, error) {

	const perPage = 50

	var saved int
	for len(ids) > 0 {
		batch := ids
		if len(batch) > perPage {
			batch = batch[:perPage]
		}
		ids = ids[len(batch):]

		media, err := i.al.MediaByIDs(ctx, batch)
		incomplete := errors.Is(err, anilist.ErrIncomplete)
		if err != nil && !incomplete {
			return saved, err
		}

		if anilist.UsedSaved(ctx) {
			return saved, nil
		}
		n, err := i.Save(ctx, media)
		if err != nil {
			return saved, err
		}
		saved += n
		i.savedLive(ctx, media)

		returned := make(map[int]bool, len(media))
		for _, m := range media {
			returned[m.ID] = true
		}
		var missing []int
		for _, id := range batch {
			if !returned[id] && !incomplete {
				missing = append(missing, id)
			}
		}
		if err := i.store.MarkDead(ctx, missing); err != nil {
			i.log.Warn("mark unresolved ids", "count", len(missing), "err", err)
		}
	}
	return saved, nil
}

func (i *Importer) savedLive(ctx context.Context, media []anilist.Media) {
	ids := make([]int, len(media))
	for n, m := range media {
		ids[n] = m.ID
	}
	unknown, err := i.store.NotInCorpus(ctx, ids)
	if err != nil {
		return
	}
	i.recent.note(slices.DeleteFunc(ids, func(id int) bool { return slices.Contains(unknown, id) }), time.Now())
}

func (i *Importer) Save(ctx context.Context, media []anilist.Media) (int, error) {

	if len(media) == 0 || anilist.UsedSaved(ctx) {
		return 0, nil
	}
	rows := make([]store.Anime, 0, len(media))
	for _, m := range media {
		rows = append(rows, toAnime(m))
	}
	if _, err := i.store.ImportList(ctx, rows, nil, store.ImportMerge); err != nil {
		return 0, err
	}
	i.checked(ctx, rows)
	return len(rows), nil
}

func (i *Importer) checked(ctx context.Context, rows []store.Anime) {
	ids := make([]int, len(rows))
	for n, a := range rows {
		ids[n] = a.ID
	}
	if err := i.store.MarkSynced(ctx, ids, time.Now()); err != nil {
		i.log.Warn("mark shows checked", "count", len(ids), "err", err)
	}
	if err := i.store.Revive(ctx, ids); err != nil {
		i.log.Warn("bring back shows anilist answers for", "count", len(ids), "err", err)
	}
}

func toAnime(m anilist.Media) store.Anime {
	a := store.Anime{
		ID: m.ID, MalID: m.IDMal,
		English: m.Title.English, Native: m.Title.Native,
		Synonyms: jsonArray(m.Synonyms), Genres: jsonArray(m.Genres),
		Studios: jsonArray(m.Studios.Names()), Tags: jsonOf(m.Tags),
		Format: m.Format, Status: m.Status, Episodes: m.Episodes, Duration: m.Duration,
		Season: m.Season, SeasonYear: m.SeasonYear, Country: m.CountryOfOrigin,
		IsAdult: m.IsAdult, Description: m.Description, Source: m.Source,
		Cover: m.CoverImage.ExtraLarge, CoverColor: m.CoverImage.Color,
		CoverMedium: m.CoverImage.Medium, Banner: m.BannerImage,
		AverageScore: m.AverageScore, MeanScore: m.MeanScore,
		Popularity: m.Popularity, Favourites: m.Favourites,
		StartDate: m.StartDate.String(), EndDate: m.EndDate.String(),
	}
	if m.Trailer != nil {
		a.TrailerID, a.TrailerSite = m.Trailer.ID, m.Trailer.Site
	}

	switch {
	case m.Title.Romaji != nil:
		a.Romaji = *m.Title.Romaji
	case m.Title.UserPreferred != nil:
		a.Romaji = *m.Title.UserPreferred
	}
	if m.NextAiring != nil {
		a.NextEpisode = &m.NextAiring.Episode
		a.NextAiringAt = &m.NextAiring.AiringAt
	}
	kept := m
	kept.Trending = nil
	if kept.NextAiring != nil {
		next := *kept.NextAiring
		next.TimeUntilAiring = 0
		kept.NextAiring = &next
	}
	if b, err := json.Marshal(kept); err == nil {
		media := string(b)
		a.Media = &media
	}
	return a
}

func toEntry(e anilist.ListEntry) store.Entry {
	return store.Entry{
		ID: e.ID, AnimeID: e.MediaID, Status: e.Status,
		Progress: e.Progress, Score: e.Score, Repeat: e.Repeat, Notes: e.Notes,
		Private: e.Private, Hidden: e.Hidden,
		StartedAt: e.StartedAt.String(), CompletedAt: e.CompletedAt.String(),
		UpdatedAt: e.UpdatedAt,
	}
}

func jsonArray(v []string) string {
	if v == nil {
		v = []string{}
	}
	b, _ := json.Marshal(v)
	return string(b)
}

func jsonOf(v any) string {
	b, err := json.Marshal(v)
	if err != nil || string(b) == "null" {
		return "[]"
	}
	return string(b)
}
