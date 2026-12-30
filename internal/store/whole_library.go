package store

import (
	"context"
	"encoding/json"
)

type WholeItem struct {
	LibraryItem
	Native     *string  `json:"native,omitempty"`
	Synonyms   []string `json:"synonyms"`
	Season     *string  `json:"season,omitempty"`
	SeasonYear *int     `json:"seasonYear,omitempty"`
	Genres     []string `json:"genres"`
	Studios    []string `json:"studios"`
	StartDate  string   `json:"startDate,omitempty"`
	EndDate    string   `json:"endDate,omitempty"`
	Minutes    int      `json:"minutes,omitempty"`
	Thumb      *string  `json:"thumb,omitempty"`
	OnPC       int      `json:"onPc"`
	Added      int64    `json:"added,omitempty"`
	AddedRank  int64    `json:"addedRank"`
	Updated    int64    `json:"updated,omitempty"`
	Repeat     int      `json:"repeat,omitempty"`
}

const wholeFrom = `
FROM (SELECT anime_id FROM list_entry
      UNION SELECT u.anime_id FROM user_anime u WHERE ` + favouritesWhere + `) w
JOIN anime a ON a.id = w.anime_id
LEFT JOIN list_entry e ON e.anime_id = a.id`

const wholeQuery = `
SELECT ` + libraryColumns + wholeFrom + latestPlayback + `
ORDER BY a.id`

const wholeFactsQuery = `
SELECT a.id, a.title_native, a.synonyms, a.season,
       coalesce(a.season_year, CAST(nullif(substr(a.start_date, 1, 4), '') AS INTEGER)), a.genres, a.studios,
       coalesce(a.start_date, ''), coalesce(a.end_date, ''), coalesce(a.duration, 0), a.cover_medium,
       coalesce(e.added_at, 0), coalesce(CASE WHEN e.id < 0 THEN 1099511627776 - e.id ELSE e.id END, 0),
       coalesce(e.local_updated_at, 0), coalesce(e.repeat_count, 0)` + wholeFrom + `
ORDER BY a.id`

const onPCQuery = `
SELECT anime_id, count(*) FROM (
    SELECT f.anime_id, CAST(f.ep_key AS INTEGER) AS episode FROM cache_entry c
    JOIN episode_file f ON f.info_hash = c.info_hash AND f.file_index = c.file_index
    WHERE c.complete = 1 AND f.anime_id IS NOT NULL
    UNION
    SELECT anime_id, coalesce(episode, 0) FROM local_file WHERE missing = 0 AND anime_id IS NOT NULL
) GROUP BY anime_id`

func (s *Store) WholeLibrary(ctx context.Context) ([]WholeItem, error) {
	mode := s.TitleMode(ctx, 0)
	undated := s.undatedNext(ctx)
	tx, err := s.r.BeginTx(ctx, nil)
	if err != nil {
		return nil, err
	}
	defer tx.Rollback()

	shows, err := libraryRows(ctx, tx, mode, wholeQuery)
	if err != nil {
		return nil, err
	}
	out := make([]WholeItem, len(shows))
	at := make(map[int]int, len(shows))
	for i, show := range shows {
		if n, ok := undated[show.ID]; ok && show.NextEpisode == nil {
			show.NextEpisode = &n
		}
		out[i].LibraryItem, at[show.ID] = show, i
	}

	facts, err := tx.QueryContext(ctx, wholeFactsQuery)
	if err != nil {
		return nil, err
	}
	defer facts.Close()
	for facts.Next() {
		var id int
		var it WholeItem
		var synonyms, genres, studios string
		if err := facts.Scan(&id, &it.Native, &synonyms, &it.Season, &it.SeasonYear, &genres, &studios,
			&it.StartDate, &it.EndDate, &it.Minutes, &it.Thumb, &it.Added, &it.AddedRank, &it.Updated,
			&it.Repeat); err != nil {
			return nil, err
		}
		i, ok := at[id]
		if !ok {
			continue
		}
		it.LibraryItem = out[i].LibraryItem
		it.Synonyms, it.Genres, it.Studios = words(synonyms), words(genres), words(studios)
		out[i] = it
	}
	if err := facts.Err(); err != nil {
		return nil, err
	}

	kept, err := tx.QueryContext(ctx, onPCQuery)
	if err != nil {
		return nil, err
	}
	defer kept.Close()
	for kept.Next() {
		var id, n int
		if err := kept.Scan(&id, &n); err != nil {
			return nil, err
		}
		if i, ok := at[id]; ok {
			out[i].OnPC = n
		}
	}
	return out, kept.Err()
}

func words(list string) []string {
	out := []string{}
	if json.Unmarshal([]byte(list), &out) != nil || out == nil {
		return []string{}
	}
	return out
}
