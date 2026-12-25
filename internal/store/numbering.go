package store

import "context"

func (s *Store) LastCatalogued(ctx context.Context, animeID int) int {
	var last int
	if err := s.r.QueryRowContext(ctx,
		`SELECT coalesce(max(number), 0) FROM episode WHERE anime_id = ? AND is_special = 0`, animeID).Scan(&last); err != nil {
		return 0
	}
	return last
}

func (s *Store) NumberInEntry(ctx context.Context, animeID, season, episode int) (number int, fromStart bool) {
	if err := s.r.QueryRowContext(ctx, `
		SELECT coalesce(max(season_number = 1 AND number = 1 AND coalesce(tvdb_number, 1) = 1), 0),
		       coalesce(min(CASE WHEN season_number = ?2 AND tvdb_number = ?3 THEN number END),
		                min(CASE WHEN season_number = ?2 AND number = ?3 THEN number END), 0)
		FROM episode WHERE anime_id = ?1 AND is_special = 0`, animeID, season, episode).Scan(&fromStart, &number); err != nil {
		return 0, false
	}
	return number, fromStart
}

func (s *Store) AirsAt(ctx context.Context, animeID, episode int) int64 {
	var at int64
	if err := s.r.QueryRowContext(ctx, `
		SELECT coalesce(CASE WHEN a.next_episode = ?2 THEN a.next_airing_at END,
		                (SELECT air_date FROM episode WHERE anime_id = a.id AND number = ?2 AND is_special = 0), 0)
		FROM anime a WHERE a.id = ?1`, animeID, episode).Scan(&at); err != nil {
		return 0
	}
	return at
}
