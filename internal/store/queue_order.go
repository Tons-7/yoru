package store

import (
	"context"
	"database/sql"
	"errors"
	"strconv"
	"strings"
	"time"
)

type lineSpot struct {
	animeID int
	epKey   string
	at      int64
}

func (s *Store) MoveQueued(ctx context.Context, animeID int, epKey, to string) (bool, error) {
	return s.moveInLine(ctx, animeID, epKey, func(rest []lineSpot, i int) (int, bool) {
		switch to {
		case "up":
			return max(i-1, 0), true
		case "down":
			return min(i+1, len(rest)), true
		case "top":
			return 0, true
		case "bottom":
			return len(rest), true
		}
		return 0, false
	})
}

func (s *Store) MoveQueuedNear(ctx context.Context, animeID int, epKey string, targetAnime int, targetEp string, after bool) (bool, error) {
	return s.moveInLine(ctx, animeID, epKey, func(rest []lineSpot, _ int) (int, bool) {
		for k, l := range rest {
			if l.animeID == targetAnime && l.epKey == targetEp {
				if after {
					return k + 1, true
				}
				return k, true
			}
		}
		return 0, false
	})
}

func (s *Store) moveInLine(ctx context.Context, animeID int, epKey string, place func(rest []lineSpot, i int) (int, bool)) (bool, error) {
	tx, err := s.w.BeginTx(ctx, nil)
	if err != nil {
		return false, err
	}
	defer tx.Rollback()

	rows, err := tx.QueryContext(ctx, `
		SELECT anime_id, ep_key, queued_at FROM download_queue
		WHERE state IN ('pending', 'paused') ORDER BY queued_at, anime_id, episode`)
	if err != nil {
		return false, err
	}
	var line []lineSpot
	for rows.Next() {
		var l lineSpot
		if err := rows.Scan(&l.animeID, &l.epKey, &l.at); err != nil {
			rows.Close()
			return false, err
		}
		line = append(line, l)
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return false, err
	}

	i := -1
	for k, l := range line {
		if l.animeID == animeID && l.epKey == epKey {
			i = k
		}
	}
	if i < 0 {
		return false, nil
	}
	moving := line[i]
	rest := append(append([]lineSpot{}, line[:i]...), line[i+1:]...)
	at, ok := place(rest, i)
	if !ok || at == i {
		return false, nil
	}
	order := append(append(append([]lineSpot{}, rest[:at]...), moving), rest[at:]...)
	base := min(line[0].at, time.Now().Unix()-int64(len(order))+1)
	if _, err := tx.ExecContext(ctx, `UPDATE download_queue SET queued_at = ?1 - 1 WHERE state = 'active' AND queued_at >= ?1`,
		base); err != nil {
		return false, err
	}
	for k, l := range order {
		if _, err := tx.ExecContext(ctx, `UPDATE download_queue SET queued_at = ? WHERE anime_id = ? AND ep_key = ?`,
			base+int64(k), l.animeID, l.epKey); err != nil {
			return false, err
		}
	}
	if at == 0 {
		if _, err := tx.ExecContext(ctx, `UPDATE download_queue SET retry_at = NULL WHERE anime_id = ? AND ep_key = ?`,
			animeID, epKey); err != nil {
			return false, err
		}
	}
	return true, tx.Commit()
}

func (s *Store) ClaimQueued(ctx context.Context, animeID int, epKey string) (QueuedDownload, bool, error) {
	var q QueuedDownload
	var hash, name *string
	err := s.w.QueryRowContext(ctx, `
		UPDATE download_queue SET state = 'active', started_at = ?, retry_at = NULL
		WHERE anime_id = ? AND ep_key = ? AND state = 'pending'
		RETURNING anime_id, ep_key, episode, season, info_hash, release_name, attempts`,
		time.Now().Unix(), animeID, epKey).Scan(&q.AnimeID, &q.EpKey, &q.Episode, &q.Season, &hash, &name, &q.Attempts)
	if errors.Is(err, sql.ErrNoRows) {
		return QueuedDownload{}, false, nil
	}
	if err != nil {
		return QueuedDownload{}, false, err
	}
	q.InfoHash, q.Release, q.State = deref(hash), deref(name), "active"
	return q, true, nil
}

func (s *Store) NextFromTorrents(ctx context.Context, hashes []string, downloading func(hash string, file int) bool) (QueuedDownload, bool, error) {
	if len(hashes) == 0 {
		return QueuedDownload{}, false, nil
	}
	args := []any{time.Now().UnixMilli()}
	for _, h := range hashes {
		args = append(args, strings.ToLower(h))
	}
	rows, err := s.r.QueryContext(ctx, `
		SELECT q.anime_id, q.ep_key, f.info_hash, f.file_index FROM download_queue q
		JOIN torrent_file f ON f.anime_id = q.anime_id AND f.ep_key = q.ep_key AND f.selected = 1
		WHERE q.state = 'pending' AND (q.retry_at IS NULL OR q.retry_at <= ?)
		  AND lower(f.info_hash) IN (`+strings.TrimSuffix(strings.Repeat("?,", len(hashes)), ",")+`)
		  AND (q.info_hash IS NULL OR lower(q.info_hash) = lower(f.info_hash))
		ORDER BY q.queued_at, q.anime_id, q.episode`, args...)
	if err != nil {
		return QueuedDownload{}, false, err
	}
	type rider struct {
		animeID int
		epKey   string
		hash    string
		file    int
	}
	var riders []rider
	for rows.Next() {
		var r rider
		if err := rows.Scan(&r.animeID, &r.epKey, &r.hash, &r.file); err != nil {
			rows.Close()
			return QueuedDownload{}, false, err
		}
		riders = append(riders, r)
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return QueuedDownload{}, false, err
	}
	for _, r := range riders {
		if downloading != nil && !downloading(r.hash, r.file) {
			continue
		}
		if q, ok, err := s.ClaimQueued(ctx, r.animeID, r.epKey); err != nil || ok {
			return q, ok, err
		}
	}
	return QueuedDownload{}, false, nil
}

func (s *Store) PrioritiseWaiting(ctx context.Context, animeID int, epKey string) (bool, error) {
	res, err := s.w.ExecContext(ctx, `
		UPDATE download_queue
		SET queued_at = coalesce((SELECT min(queued_at) FROM download_queue), queued_at) - 1,
		    retry_at = NULL, attempts = 0, state = 'pending', error = CASE WHEN state = 'paused' THEN NULL ELSE error END
		WHERE anime_id = ? AND ep_key = ? AND state IN ('pending', 'paused')`, animeID, epKey)
	if err != nil {
		return false, err
	}
	n, err := res.RowsAffected()
	return n > 0, err
}

func (s *Store) SetQueuedPaused(ctx context.Context, animeID int, epKey string, paused bool) (bool, error) {
	query := `UPDATE download_queue SET state = 'pending', retry_at = NULL, attempts = 0, error = NULL
		WHERE anime_id = ? AND ep_key = ? AND state = 'paused'`
	if paused {
		query = `UPDATE download_queue SET state = 'paused', started_at = NULL, retry_at = NULL, error = NULL
			WHERE anime_id = ? AND ep_key = ? AND state IN ('pending', 'active')`
	}
	res, err := s.w.ExecContext(ctx, query, animeID, epKey)
	if err != nil {
		return false, err
	}
	n, err := res.RowsAffected()
	return n > 0, err
}

func (s *Store) DropFinishedPaused(ctx context.Context) (int, error) {
	res, err := s.w.ExecContext(ctx, `
		DELETE FROM download_queue WHERE state = 'paused' AND EXISTS (
			SELECT 1 FROM torrent_file f
			JOIN cache_entry c ON c.info_hash = f.info_hash AND c.file_index IN (f.file_index, ?)
			WHERE f.anime_id = download_queue.anime_id AND f.ep_key = download_queue.ep_key
			  AND f.selected = 1 AND c.complete = 1
			  AND (coalesce(download_queue.info_hash, '') = '' OR lower(download_queue.info_hash) = lower(f.info_hash)))`, WholeTorrent)
	if err != nil {
		return 0, err
	}
	n, err := res.RowsAffected()
	return int(n), err
}

type releaseEpisode struct {
	animeID  int
	epKey    string
	complete bool
	kept     bool
	name     string
}

func (s *Store) ReleaseEpisodes(ctx context.Context, infoHash string, fileIndex int) ([]EpisodeRef, error) {
	eps, err := s.releaseEpisodes(ctx, infoHash, fileIndex)
	out := make([]EpisodeRef, 0, len(eps))
	for _, e := range eps {
		out = append(out, EpisodeRef{AnimeID: e.animeID, EpKey: e.epKey})
	}
	return out, err
}

func (s *Store) releaseEpisodes(ctx context.Context, infoHash string, fileIndex int) ([]releaseEpisode, error) {
	rows, err := s.r.QueryContext(ctx, `
		SELECT f.anime_id, f.ep_key, coalesce(max(c.complete), 0), coalesce(max(c.kept), 0), coalesce(t.name, '')
		FROM torrent_file f
		JOIN torrent t ON t.info_hash = f.info_hash
		LEFT JOIN cache_entry c ON c.info_hash = f.info_hash AND (c.file_index = f.file_index OR c.file_index = ?)
		WHERE lower(f.info_hash) = lower(?) AND f.selected = 1 AND f.anime_id IS NOT NULL AND f.ep_key IS NOT NULL
		  AND (? < 0 OR f.file_index = ?)
		GROUP BY f.anime_id, f.ep_key
		ORDER BY f.anime_id, CAST(f.ep_key AS INTEGER), f.ep_key`, WholeTorrent, infoHash, fileIndex, fileIndex)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []releaseEpisode
	for rows.Next() {
		var e releaseEpisode
		var complete, kept int
		if err := rows.Scan(&e.animeID, &e.epKey, &complete, &kept, &e.name); err != nil {
			return nil, err
		}
		e.complete, e.kept = complete == 1, kept == 1
		out = append(out, e)
	}
	return out, rows.Err()
}

func (s *Store) pickAgain(ctx context.Context, infoHash string, e releaseEpisode) error {
	_, err := s.w.ExecContext(ctx, `
		UPDATE torrent_file SET picked = 1
		WHERE lower(info_hash) = lower(?) AND anime_id = ? AND ep_key = ? AND selected = 1 AND picked = 0
		  AND EXISTS (SELECT 1 FROM torrent_file o
		              JOIN cache_entry c ON c.info_hash = o.info_hash AND c.file_index = o.file_index AND c.complete = 1
		              WHERE o.anime_id = torrent_file.anime_id AND o.ep_key = torrent_file.ep_key AND o.selected = 0)`,
		infoHash, e.animeID, e.epKey)
	return err
}

func (s *Store) QueuedRelease(ctx context.Context, animeID int, epKey string) string {
	var hash sql.NullString
	_ = s.r.QueryRowContext(ctx, `SELECT info_hash FROM download_queue WHERE anime_id = ? AND ep_key = ?`, animeID, epKey).Scan(&hash)
	return hash.String
}

func (s *Store) SetReleaseQueuedPaused(ctx context.Context, infoHash string, fileIndex int, paused bool) (int, error) {
	episodes, err := s.releaseEpisodes(ctx, infoHash, fileIndex)
	if err != nil {
		return 0, err
	}
	state := "pending"
	if paused {
		state = "paused"
	}
	n := 0
	for _, e := range episodes {
		if e.complete {
			continue
		}
		if !paused {
			if err := s.pickAgain(ctx, infoHash, e); err != nil {
				return n, err
			}
		}
		changed, err := s.SetQueuedPaused(ctx, e.animeID, e.epKey, paused)
		if err != nil {
			return n, err
		}
		if changed {
			n++
			continue
		}
		if !e.kept {
			continue
		}
		episode, _ := strconv.Atoi(e.epKey)
		added, err := s.w.ExecContext(ctx, `
			INSERT INTO download_queue (anime_id, ep_key, episode, season, state, queued_at, info_hash, release_name)
			VALUES (?, ?, ?, 0, ?, coalesce((SELECT max(queued_at) FROM download_queue), ?) + 1, ?, ?)
			ON CONFLICT DO NOTHING`,
			e.animeID, e.epKey, episode, state, time.Now().Unix(), strings.ToLower(infoHash), e.name)
		if err != nil {
			return n, err
		}
		if inserted, _ := added.RowsAffected(); inserted > 0 {
			n++
		}
	}
	if fileIndex < 0 {
		from, to := "paused", "pending"
		if paused {
			from, to = "pending", "paused"
		}
		res, err := s.w.ExecContext(ctx, `UPDATE download_queue SET state = ?, attempts = 0 WHERE state = ? AND lower(info_hash) = lower(?)`,
			to, from, infoHash)
		if err != nil {
			return n, err
		}
		more, _ := res.RowsAffected()
		n += int(more)
	}
	return n, nil
}
