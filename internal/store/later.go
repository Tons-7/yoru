package store

import (
	"context"
	"database/sql"
	"errors"
	"math"
	"strconv"
	"time"
)

type LaterDownload struct {
	AnimeID  int     `json:"animeId"`
	Season   int     `json:"season"`
	Episodes []int   `json:"episodes"`
	StartAt  int64   `json:"startAt"`
	Title    string  `json:"title"`
	Cover    *string `json:"cover,omitempty"`
	Film     bool    `json:"film,omitempty"`

	Chosen []PlannedEpisode `json:"chosen,omitempty"`
}

type PlannedEpisode struct {
	Episode  int    `json:"episode"`
	Season   int    `json:"season,omitempty"`
	StartAt  int64  `json:"startAt,omitempty"`
	InfoHash string `json:"infoHash,omitempty"`
	Release  string `json:"release,omitempty"`
}

const (
	startsNow = `DELETE FROM download_later WHERE anime_id = ? AND episode = ?`
	seenPlans = `DELETE FROM download_later WHERE anime_id = ? AND episode > ? AND episode <= ?`
)

func (s *Store) plansSeen(ctx context.Context, animeID, before, episode int) ([]PlannedEpisode, error) {
	rows, err := s.r.QueryContext(ctx, `
		SELECT episode, season, start_at, coalesce(info_hash, ''), coalesce(release_name, '') FROM download_later
		WHERE anime_id = ?1 AND (episode = ?3 OR episode > ?2 AND episode < ?3) ORDER BY episode`, animeID, before, episode)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []PlannedEpisode
	for rows.Next() {
		var one PlannedEpisode
		if err := rows.Scan(&one.Episode, &one.Season, &one.StartAt, &one.InfoHash, &one.Release); err != nil {
			return nil, err
		}
		out = append(out, one)
	}
	return out, rows.Err()
}

func planAgain(ctx context.Context, tx *sql.Tx, animeID int, plans []PlannedEpisode) error {
	for _, one := range plans {
		if one.Episode <= 0 || one.StartAt <= 0 {
			continue
		}
		if _, err := tx.ExecContext(ctx, `
			INSERT INTO download_later (anime_id, episode, season, start_at, info_hash, release_name)
			SELECT ?1, ?2, ?3, ?4, ?5, ?6
			WHERE NOT EXISTS (SELECT 1 FROM download_queue WHERE anime_id = ?1 AND ep_key = ?7)
			ON CONFLICT(anime_id, episode) DO NOTHING`,
			animeID, one.Episode, one.Season, one.StartAt, nullable(one.InfoHash), nullable(one.Release),
			strconv.Itoa(one.Episode)); err != nil {
			return err
		}
	}
	return nil
}

func (s *Store) PlanDownloads(ctx context.Context, animeID, season int, episodes []int, at time.Time, chosen ...PlannedEpisode) (int, error) {
	if err := s.EnsureAnime(ctx, animeID); err != nil {
		return 0, err
	}
	picks := map[int]PlannedEpisode{}
	for _, one := range chosen {
		if one.InfoHash != "" {
			picks[one.Episode] = one
		}
	}
	tx, err := s.w.BeginTx(ctx, nil)
	if err != nil {
		return 0, err
	}
	defer tx.Rollback()
	planned := 0
	for _, episode := range episodes {
		if episode <= 0 {
			continue
		}
		var hash, release *string
		if err := tx.QueryRowContext(ctx, `
			DELETE FROM download_queue WHERE anime_id = ? AND ep_key = ? AND state <> 'active'
			RETURNING info_hash, release_name`,
			animeID, strconv.Itoa(episode)).Scan(&hash, &release); err != nil && !errors.Is(err, sql.ErrNoRows) {
			return 0, err
		}
		var running bool
		if err := tx.QueryRowContext(ctx, `SELECT EXISTS (SELECT 1 FROM download_queue WHERE anime_id = ? AND ep_key = ?)`,
			animeID, strconv.Itoa(episode)).Scan(&running); err != nil {
			return 0, err
		}
		if running {
			continue
		}
		if pick, ok := picks[episode]; ok && hash == nil {
			hash, release = &pick.InfoHash, &pick.Release
		}
		if _, err := tx.ExecContext(ctx, `
			INSERT INTO download_later (anime_id, episode, season, start_at, info_hash, release_name) VALUES (?,?,?,?,?,?)
			ON CONFLICT(anime_id, episode) DO UPDATE SET season = excluded.season, start_at = excluded.start_at,
			    release_name = CASE WHEN excluded.info_hash IS NULL THEN download_later.release_name ELSE excluded.release_name END,
			    info_hash = coalesce(excluded.info_hash, download_later.info_hash)`,
			animeID, episode, season, at.Unix(), hash, release); err != nil {
			return 0, err
		}
		planned++
	}
	return planned, tx.Commit()
}

func (s *Store) LaterDownloads(ctx context.Context) ([]LaterDownload, error) {
	return s.laterUntil(ctx, math.MaxInt64)
}

func (s *Store) laterUntil(ctx context.Context, until int64) ([]LaterDownload, error) {
	mode := s.TitleMode(ctx, 0)
	rows, err := s.r.QueryContext(ctx, `
		SELECT l.anime_id, l.season, l.episode, l.start_at, a.title_romaji, a.title_english, a.cover_url,
		       coalesce(a.format, '') = 'MOVIE', coalesce(l.info_hash, ''), coalesce(l.release_name, '')
		FROM download_later l LEFT JOIN anime a ON a.id = l.anime_id
		WHERE l.start_at <= ?
		ORDER BY l.start_at, l.anime_id, l.season, l.episode`, until)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := []LaterDownload{}
	for rows.Next() {
		var one LaterDownload
		var pick PlannedEpisode
		var romaji, english *string
		if err := rows.Scan(&one.AnimeID, &one.Season, &pick.Episode, &one.StartAt, &romaji, &english, &one.Cover, &one.Film,
			&pick.InfoHash, &pick.Release); err != nil {
			return nil, err
		}
		if pick.InfoHash != "" {
			one.Chosen = []PlannedEpisode{pick}
		}
		if n := len(out); n > 0 && out[n-1].AnimeID == one.AnimeID && out[n-1].Season == one.Season && out[n-1].StartAt == one.StartAt {
			out[n-1].Episodes = append(out[n-1].Episodes, pick.Episode)
			out[n-1].Chosen = append(out[n-1].Chosen, one.Chosen...)
			continue
		}
		if romaji != nil {
			one.Title = PickTitle(mode, *romaji, english)
		}
		one.Episodes = []int{pick.Episode}
		out = append(out, one)
	}
	return out, rows.Err()
}

func (s *Store) StartsLater(ctx context.Context, animeID, episode int) bool {
	var planned bool
	err := s.r.QueryRowContext(ctx, `SELECT EXISTS (SELECT 1 FROM download_later WHERE anime_id = ? AND episode = ?)`,
		animeID, episode).Scan(&planned)
	return err == nil && planned
}

func (s *Store) DropLater(ctx context.Context, animeID int, episodes []int) (int, error) {
	tx, err := s.w.BeginTx(ctx, nil)
	if err != nil {
		return 0, err
	}
	defer tx.Rollback()
	gone := 0
	for _, episode := range episodes {
		res, err := tx.ExecContext(ctx, startsNow, animeID, episode)
		if err != nil {
			return 0, err
		}
		n, _ := res.RowsAffected()
		gone += int(n)
	}
	return gone, tx.Commit()
}

func (s *Store) StartLater(ctx context.Context, now time.Time) ([]EpisodeRef, error) {
	due, err := s.laterUntil(ctx, now.Unix())
	if err != nil || len(due) == 0 {
		return nil, err
	}
	var started []EpisodeRef
	var failed error
	for _, one := range due {
		if _, err := s.EnqueueNew(ctx, one.AnimeID, one.Season, one.Episodes); err != nil {
			failed = errors.Join(failed, err)
			continue
		}
		for _, episode := range one.Episodes {
			started = append(started, EpisodeRef{AnimeID: one.AnimeID, EpKey: strconv.Itoa(episode)})
		}
	}
	return started, failed
}
