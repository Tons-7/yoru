package store

import (
	"context"
	"database/sql"
)

func (s *Store) SequelsMissed(ctx context.Context, limit int, adult bool) ([]int, error) {
	rows, err := s.r.QueryContext(ctx, `
		SELECT r.related_id
		FROM list_entry l
		JOIN relation r      ON r.anime_id = l.anime_id AND r.kind = 'SEQUEL'
		LEFT JOIN anime a    ON a.id = r.related_id
		LEFT JOIN list_entry n ON n.anime_id = r.related_id
		WHERE l.status IN ('COMPLETED', 'REPEATING')
		  AND n.anime_id IS NULL
		  AND NOT EXISTS (SELECT 1 FROM user_anime u
		                  WHERE u.anime_id = r.related_id AND (u.favourite = 1 OR u.hidden = 1))
		  AND coalesce(a.status, '') IN ('', 'FINISHED', 'RELEASING')
		  AND coalesce(a.format, '') <> 'MUSIC'
		  AND (?2 OR coalesce(a.is_adult, 0) = 0)
		GROUP BY r.related_id
		ORDER BY max(coalesce(a.start_date, '')) DESC
		LIMIT ?1`, limit, adult)
	return s.ids(rows, err)
}

func (s *Store) TopScored(ctx context.Context, limit int) ([]int, error) {
	rows, err := s.r.QueryContext(ctx, `
		SELECT anime_id FROM list_entry
		WHERE status IN ('COMPLETED', 'REPEATING', 'CURRENT', 'PAUSED') AND anime_id > 0
		ORDER BY score DESC, coalesce(completed_at, '') DESC, anime_id DESC
		LIMIT ?`, limit)
	return s.ids(rows, err)
}

func (s *Store) Known(ctx context.Context) (map[int]bool, error) {
	ids, err := s.ids(s.r.QueryContext(ctx, `
		SELECT anime_id FROM list_entry
		UNION SELECT anime_id FROM user_anime WHERE favourite = 1 OR hidden = 1`))
	listed := make(map[int]bool, len(ids))
	for _, id := range ids {
		listed[id] = true
	}
	return listed, err
}

func (s *Store) Favourites(ctx context.Context) (map[int]bool, error) {
	ids, err := s.ids(s.r.QueryContext(ctx, `SELECT anime_id FROM user_anime WHERE favourite = 1`))
	if err != nil {
		return nil, err
	}
	liked := make(map[int]bool, len(ids))
	for _, id := range ids {
		liked[id] = true
	}
	return liked, nil
}

func (s *Store) ids(rows *sql.Rows, err error) ([]int, error) {
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var ids []int
	for rows.Next() {
		var id int
		if err := rows.Scan(&id); err != nil {
			return nil, err
		}
		ids = append(ids, id)
	}
	return ids, rows.Err()
}

const offTheList = `NOT EXISTS (SELECT 1 FROM list_entry l WHERE l.anime_id = u.anime_id)`

func (s *Store) HiddenIDs(ctx context.Context) (map[int]bool, error) {
	ids, err := s.ids(s.r.QueryContext(ctx, `SELECT anime_id FROM user_anime u WHERE hidden = 1 AND `+offTheList))
	out := make(map[int]bool, len(ids))
	for _, id := range ids {
		out[id] = true
	}
	return out, err
}

type HiddenShow struct {
	AnimeID int    `json:"animeId"`
	Title   string `json:"title"`
	Cover   string `json:"cover,omitempty"`
}

func (s *Store) HiddenShows(ctx context.Context) ([]HiddenShow, error) {
	mode := s.TitleMode(ctx, 0)
	rows, err := s.r.QueryContext(ctx, `
		SELECT u.anime_id, coalesce(a.title_romaji, ''), a.title_english, coalesce(a.cover_url, '')
		FROM user_anime u LEFT JOIN anime a ON a.id = u.anime_id
		WHERE u.hidden = 1 AND `+offTheList+` ORDER BY u.updated_at DESC`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := []HiddenShow{}
	for rows.Next() {
		var h HiddenShow
		var romaji string
		var english *string
		if err := rows.Scan(&h.AnimeID, &romaji, &english, &h.Cover); err != nil {
			return nil, err
		}
		h.Title = PickTitle(mode, romaji, english)
		out = append(out, h)
	}
	return out, rows.Err()
}
