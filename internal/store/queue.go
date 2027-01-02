package store

import (
	"context"
	"database/sql"
	"errors"
	"strconv"
	"strings"
	"time"
)

type QueuedDownload struct {
	AnimeID  int     `json:"animeId"`
	EpKey    string  `json:"epKey"`
	Episode  int     `json:"episode"`
	Season   int     `json:"season"`
	State    string  `json:"state"`
	Error    *string `json:"error,omitempty"`
	Title    string  `json:"title,omitempty"`
	Cover    *string `json:"cover,omitempty"`
	InfoHash string  `json:"infoHash,omitempty"`
	Release  string  `json:"release,omitempty"`
	Found    string  `json:"found,omitempty"`
	Attempts int     `json:"attempts,omitempty"`
	RetryAt  int64   `json:"retryAt,omitempty"`
}

func (s *Store) SetQueuedRelease(ctx context.Context, animeID int, epKey, infoHash, name string) (bool, error) {
	res, err := s.w.ExecContext(ctx, `
		UPDATE download_queue SET info_hash = ?, release_name = ?, error = NULL, attempts = 0, retry_at = NULL,
		    state = CASE WHEN state = 'failed' THEN 'pending' ELSE state END
		WHERE anime_id = ? AND ep_key = ?`, nullable(infoHash), nullable(name), animeID, epKey)
	if err != nil {
		return false, err
	}
	n, _ := res.RowsAffected()
	return n > 0, nil
}

func (s *Store) EnqueueRelease(ctx context.Context, animeID, season, episode int, infoHash, name string) error {
	if err := s.EnsureAnime(ctx, animeID); err != nil {
		return err
	}
	_, err := s.w.ExecContext(ctx, `
		INSERT INTO download_queue (anime_id, ep_key, episode, season, state, queued_at, info_hash, release_name)
		VALUES (?1,?2,?3,?4,'pending',max(?5, coalesce((SELECT max(queued_at) FROM download_queue), 0) + 1),?6,?7)
		ON CONFLICT(anime_id, ep_key) DO UPDATE SET
		    state = CASE WHEN download_queue.state IN ('failed','done') THEN 'pending' ELSE download_queue.state END,
		    info_hash = excluded.info_hash, release_name = excluded.release_name,
		    error = NULL, attempts = 0, retry_at = NULL`,
		animeID, strconv.Itoa(episode), episode, season, time.Now().Unix(), nullable(infoHash), nullable(name))
	if err != nil {
		return err
	}
	if _, err := s.w.ExecContext(ctx, `
		UPDATE torrent_file SET picked = 1
		WHERE anime_id = ? AND ep_key = ? AND selected = 1 AND lower(info_hash) = lower(?)`,
		animeID, strconv.Itoa(episode), infoHash); err != nil {
		return err
	}
	if _, err := s.w.ExecContext(ctx, startsNow, animeID, episode); err != nil {
		return err
	}
	return s.EndWait(ctx, animeID, episode)
}

func (s *Store) DropArrivedFailures(ctx context.Context) error {
	_, err := s.w.ExecContext(ctx, `
		DELETE FROM download_queue WHERE state = 'failed' AND EXISTS (
		    SELECT 1 FROM episode_file f
		    JOIN cache_entry c ON c.info_hash = f.info_hash AND c.file_index = f.file_index
		    WHERE f.anime_id = download_queue.anime_id AND f.ep_key = download_queue.ep_key
		      AND f.selected = 1 AND c.complete = 1
		      AND (coalesce(download_queue.info_hash, '') = '' OR lower(download_queue.info_hash) = lower(f.info_hash)))`)
	return err
}

func (s *Store) Enqueue(ctx context.Context, animeID, season int, episodes []int) (int, error) {
	added, err := s.EnqueueNew(ctx, animeID, season, episodes)
	return len(added), err
}

func (s *Store) EnqueueNew(ctx context.Context, animeID, season int, episodes []int) ([]int, error) {
	if animeID == 0 || len(episodes) == 0 {
		return nil, nil
	}
	if err := s.EnsureAnime(ctx, animeID); err != nil {
		return nil, err
	}

	tx, err := s.w.BeginTx(ctx, nil)
	if err != nil {
		return nil, err
	}
	defer tx.Rollback()

	stmt, err := tx.PrepareContext(ctx, `
		INSERT INTO download_queue (anime_id, ep_key, episode, season, state, queued_at, info_hash, release_name)
		SELECT ?1, ?2, ?3, ?4, 'pending', ?5, l.info_hash, l.release_name
		FROM (SELECT 1) LEFT JOIN download_later l ON l.anime_id = ?1 AND l.episode = ?3
		WHERE true
		ON CONFLICT(anime_id, ep_key) DO UPDATE SET
		    state = CASE WHEN download_queue.state IN ('failed','done')
		                 THEN 'pending' ELSE download_queue.state END,
		    release_name = CASE WHEN excluded.info_hash IS NULL THEN download_queue.release_name ELSE excluded.release_name END,
		    info_hash = coalesce(excluded.info_hash, download_queue.info_hash),
		    error = NULL, attempts = 0, retry_at = NULL`)
	if err != nil {
		return nil, err
	}
	defer stmt.Close()
	there, err := tx.PrepareContext(ctx, `
		SELECT EXISTS (SELECT 1 FROM download_queue WHERE anime_id = ?1 AND ep_key = ?2 AND state NOT IN ('failed','done'))
		    OR EXISTS (SELECT 1 FROM episode_file f
		               JOIN cache_entry c ON c.info_hash = f.info_hash AND c.file_index IN (f.file_index, ?3)
		               WHERE f.anime_id = ?1 AND f.ep_key = ?2 AND f.selected = 1 AND c.complete = 1)
		    OR EXISTS (SELECT 1 FROM local_file WHERE anime_id = ?1 AND episode = CAST(?2 AS INTEGER) AND missing = 0)`)
	if err != nil {
		return nil, err
	}
	defer there.Close()

	now := time.Now().Unix()
	var last sql.NullInt64
	if err := tx.QueryRowContext(ctx, `SELECT max(queued_at) FROM download_queue`).Scan(&last); err != nil {
		return nil, err
	}
	now = max(now, last.Int64+1)
	added := []int{}
	for _, episode := range episodes {
		if episode <= 0 {
			continue
		}
		var had bool
		if err := there.QueryRowContext(ctx, animeID, strconv.Itoa(episode), WholeTorrent).Scan(&had); err != nil {
			return nil, err
		}
		if _, err := stmt.ExecContext(ctx, animeID, strconv.Itoa(episode), episode, season, now); err != nil {
			return nil, err
		}
		if _, err := tx.ExecContext(ctx, `DELETE FROM release_wait WHERE anime_id = ? AND episode = ?`, animeID, episode); err != nil {
			return nil, err
		}
		if _, err := tx.ExecContext(ctx, startsNow, animeID, episode); err != nil {
			return nil, err
		}
		if !had {
			added = append(added, episode)
		}
	}
	return added, tx.Commit()
}

func (s *Store) NextQueued(ctx context.Context, apartFrom ...string) (QueuedDownload, bool, error) {
	var q QueuedDownload
	var hash, name *string
	now := time.Now()
	args := []any{now.Unix(), now.UnixMilli()}
	apart := ""
	if len(apartFrom) > 0 {
		hashes := strings.TrimSuffix(strings.Repeat("?,", len(apartFrom)), ",")
		apart = `AND lower(coalesce(q.info_hash, '')) NOT IN (` + hashes + `)
		         AND NOT (coalesce(q.info_hash, '') = ''
		              AND q.anime_id IN (SELECT anime_id FROM torrent_file
		                                 WHERE anime_id IS NOT NULL AND selected = 1 AND lower(info_hash) IN (` + hashes + `))
		              AND NOT EXISTS (SELECT 1 FROM torrent_file f
		                              WHERE f.anime_id = q.anime_id AND f.ep_key = q.ep_key AND f.selected = 1
		                                AND lower(f.info_hash) NOT IN (` + hashes + `)))`
		for range 3 {
			for _, h := range apartFrom {
				args = append(args, strings.ToLower(h))
			}
		}
	}
	err := s.w.QueryRowContext(ctx, `
		UPDATE download_queue SET state = 'active', started_at = ?, retry_at = NULL
		WHERE state = 'pending' AND (anime_id, ep_key) = (
		    SELECT q.anime_id, q.ep_key FROM download_queue q
		    WHERE q.state = 'pending' AND (q.retry_at IS NULL OR q.retry_at <= ?) `+apart+`
		    ORDER BY q.queued_at, q.anime_id, q.episode
		    LIMIT 1)
		RETURNING anime_id, ep_key, episode, season, info_hash, release_name, attempts`,
		args...).Scan(&q.AnimeID, &q.EpKey, &q.Episode, &q.Season, &hash, &name, &q.Attempts)
	q.InfoHash, q.Release = deref(hash), deref(name)
	if errors.Is(err, sql.ErrNoRows) {
		return QueuedDownload{}, false, nil
	}
	if err != nil {
		return QueuedDownload{}, false, err
	}
	q.State = "active"
	return q, true, nil
}

func (s *Store) PeekQueued(ctx context.Context) (QueuedDownload, bool, error) {
	q := QueuedDownload{State: "pending"}
	err := s.r.QueryRowContext(ctx, `
		SELECT anime_id, ep_key, episode, season, coalesce(info_hash, '') FROM download_queue
		WHERE state = 'pending' AND (retry_at IS NULL OR retry_at <= ?)
		ORDER BY queued_at, anime_id, episode
		LIMIT 1`, time.Now().UnixMilli()).Scan(&q.AnimeID, &q.EpKey, &q.Episode, &q.Season, &q.InfoHash)
	if errors.Is(err, sql.ErrNoRows) {
		return QueuedDownload{}, false, nil
	}
	return q, err == nil, err
}

func (s *Store) Defer(ctx context.Context, animeID int, epKey string, cause error, at time.Time) error {
	_, err := s.w.ExecContext(ctx, `
		UPDATE download_queue
		SET state = 'pending', started_at = NULL, attempts = attempts + 1, retry_at = ?, error = ?
		WHERE state = 'active' AND anime_id = ? AND ep_key = ?`,
		at.UnixMilli(), cause.Error(), animeID, epKey)
	return err
}

func (s *Store) Postpone(ctx context.Context, animeID int, epKey string, cause error, at time.Time) error {
	_, err := s.w.ExecContext(ctx, `
		UPDATE download_queue SET state = 'pending', started_at = NULL, retry_at = ?, error = ?
		WHERE state = 'active' AND anime_id = ? AND ep_key = ?`,
		at.UnixMilli(), cause.Error(), animeID, epKey)
	return err
}

func (s *Store) NextRetry(ctx context.Context) (time.Time, bool, error) {
	var at *int64
	err := s.r.QueryRowContext(ctx, `
		SELECT min(retry_at) FROM download_queue WHERE state = 'pending' AND retry_at > ?`,
		time.Now().UnixMilli()).Scan(&at)
	if err != nil || at == nil {
		return time.Time{}, false, err
	}
	return time.UnixMilli(*at), true, nil
}

func (s *Store) FinishQueued(ctx context.Context, animeID int, epKey, claimed string, cause error) error {
	tx, err := s.w.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if cause == nil {
		_, err = tx.ExecContext(ctx, `
			DELETE FROM download_queue WHERE anime_id = ? AND ep_key = ? AND coalesce(info_hash, '') = ?`,
			animeID, epKey, claimed)
	} else {
		_, err = tx.ExecContext(ctx, `
			UPDATE download_queue SET state = 'failed', error = ?
			WHERE anime_id = ? AND ep_key = ? AND state = 'active' AND coalesce(info_hash, '') = ?`,
			cause.Error(), animeID, epKey, claimed)
	}
	if err != nil {
		return err
	}
	if _, err := tx.ExecContext(ctx, `
		UPDATE download_queue SET state = 'pending', started_at = NULL
		WHERE anime_id = ? AND ep_key = ? AND state = 'active'`, animeID, epKey); err != nil {
		return err
	}
	return tx.Commit()
}

func (s *Store) RequeueActive(ctx context.Context, animeID int, epKey string) (bool, error) {
	res, err := s.w.ExecContext(ctx, `
		UPDATE download_queue SET state = 'pending', started_at = NULL
		WHERE state = 'active' AND anime_id = ? AND ep_key = ?`, animeID, epKey)
	if err != nil {
		return false, err
	}
	n, _ := res.RowsAffected()
	return n > 0, nil
}

func (s *Store) ResetActive(ctx context.Context) error {
	_, err := s.w.ExecContext(ctx, `
		UPDATE download_queue
		SET state = 'pending', started_at = NULL,
		    queued_at = coalesce((SELECT min(queued_at) FROM download_queue), queued_at) - 1
		WHERE state = 'active'`)
	return err
}

func (s *Store) Promote(ctx context.Context, animeID int, epKey string) (bool, error) {
	return s.promote(ctx, animeID, epKey, "pending", "active")
}

func (s *Store) promote(ctx context.Context, animeID int, epKey string, states ...string) (bool, error) {
	args := []any{animeID, epKey}
	for _, st := range states {
		args = append(args, st)
	}
	marks := strings.TrimSuffix(strings.Repeat("?,", len(states)), ",")
	res, err := s.w.ExecContext(ctx, `
		UPDATE download_queue
		SET queued_at = coalesce((SELECT min(queued_at) FROM download_queue), queued_at) - 1, retry_at = NULL
		WHERE anime_id = ? AND ep_key = ? AND state IN (`+marks+`)`, args...)
	if err != nil {
		return false, err
	}
	n, err := res.RowsAffected()
	return n > 0, err
}

func (s *Store) QueuedDownloads(ctx context.Context) ([]QueuedDownload, error) {
	mode := s.TitleMode(ctx, 0)

	rows, err := s.r.QueryContext(ctx, `
		SELECT q.anime_id, q.ep_key, q.episode, q.season, q.state, q.error,
		       a.title_romaji, a.title_english, a.cover_url, q.info_hash, q.release_name, q.attempts, q.retry_at
		FROM download_queue q
		LEFT JOIN anime a ON a.id = q.anime_id
		ORDER BY q.state = 'active' DESC, q.queued_at, q.anime_id, q.episode
		LIMIT 5000`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	out := []QueuedDownload{}
	for rows.Next() {
		var q QueuedDownload
		var romaji, english, hash, name *string
		var retryAt *int64
		if err := rows.Scan(&q.AnimeID, &q.EpKey, &q.Episode, &q.Season, &q.State, &q.Error,
			&romaji, &english, &q.Cover, &hash, &name, &q.Attempts, &retryAt); err != nil {
			return nil, err
		}
		q.InfoHash, q.Release = deref(hash), deref(name)
		if retryAt != nil {
			q.RetryAt = *retryAt
		}
		if romaji != nil {
			q.Title = PickTitle(mode, *romaji, english)
		}
		out = append(out, q)
	}
	return out, rows.Err()
}

func (s *Store) Dequeue(ctx context.Context, animeID int, epKey string) (int, error) {
	which := ` WHERE anime_id = ?`
	args := []any{animeID}
	if epKey != "" {
		which += ` AND ep_key = ?`
		args = append(args, epKey)
	}

	tx, err := s.w.BeginTx(ctx, nil)
	if err != nil {
		return 0, err
	}
	defer tx.Rollback()
	if _, err := tx.ExecContext(ctx, `
		UPDATE torrent_file SET picked = 0`+which+` AND selected = 1 AND picked = 1
		  AND EXISTS (SELECT 1 FROM download_queue q WHERE q.anime_id = torrent_file.anime_id
		              AND q.ep_key = torrent_file.ep_key AND lower(q.info_hash) = lower(torrent_file.info_hash))
		  AND EXISTS (SELECT 1 FROM torrent_file o
		              JOIN cache_entry c ON c.info_hash = o.info_hash AND c.file_index = o.file_index AND c.complete = 1
		              WHERE o.anime_id = torrent_file.anime_id AND o.ep_key = torrent_file.ep_key AND o.selected = 0)`,
		args...); err != nil {
		return 0, err
	}
	res, err := tx.ExecContext(ctx, `DELETE FROM download_queue`+which, args...)
	if err != nil {
		return 0, err
	}
	n, _ := res.RowsAffected()
	return int(n), tx.Commit()
}
