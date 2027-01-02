package store

import (
	"cmp"
	"context"
	"database/sql"
	"errors"
	"math"
	"slices"
	"strconv"
	"time"
)

type DirtyEntry struct {
	ID          int
	AnimeID     int
	Status      string
	Progress    int
	Episodes    int
	StartedAt   string
	CompletedAt string

	Repeat int
	Undone int

	Score int

	ScoreCleared bool
	Dirty        bool

	Changed       int64
	RemoteUpdated int
}

func (s *Store) MarkWatched(ctx context.Context, animeID, episode int) (bool, error) {
	if animeID == 0 || episode <= 0 {
		return false, nil
	}
	if err := s.EnsureAnime(ctx, animeID); err != nil {
		return false, err
	}

	now := time.Now().Unix()
	today := time.Now().Format("2006-01-02")

	tx, err := s.w.BeginTx(ctx, nil)
	if err != nil {
		return false, err
	}
	defer tx.Rollback()

	was, _, err := listProgress(ctx, tx, animeID)
	if err != nil {
		return false, err
	}
	res, err := tx.ExecContext(ctx, `
		INSERT INTO list_entry (id, anime_id, status, progress, started_at,
		                        remote_updated_at, local_updated_at, dirty, added_at)
		VALUES ((SELECT min(coalesce(min(id), 0), 0) - 1 FROM list_entry), ?, 'CURRENT', ?, ?, 0, ?, 1, unixepoch())
		ON CONFLICT(anime_id) DO UPDATE SET
		    progress = max(list_entry.progress, excluded.progress),
		    status = CASE
		        WHEN list_entry.status IN ('COMPLETED','REPEATING') THEN list_entry.status
		        ELSE 'CURRENT' END,
		    started_at = coalesce(list_entry.started_at, excluded.started_at),
		    local_updated_at = max(excluded.local_updated_at, list_entry.local_updated_at + 1),
		    dirty = CASE WHEN excluded.progress > list_entry.progress THEN 1 ELSE list_entry.dirty END
		WHERE excluded.progress > list_entry.progress
		   OR list_entry.status IS NULL`,
		animeID, episode, today, now)
	if err != nil {
		return false, err
	}

	if _, err := tx.ExecContext(ctx, `
		UPDATE list_entry SET
		    repeat_count = repeat_count + CASE WHEN status = 'REPEATING' THEN 1 ELSE 0 END,
		    repeat_undone = CASE WHEN status = 'REPEATING' THEN 0 ELSE repeat_undone END,
		    completed_from_repeat = CASE WHEN status = 'REPEATING' THEN 1 ELSE 0 END,
		    completed_at = coalesce(completed_at, ?1),
		    progress_before = NULL,
		    status = 'COMPLETED', dirty = 1,
		    local_updated_at = max(?2, local_updated_at + 1)
		WHERE anime_id = ?3
		  AND status NOT IN ('COMPLETED', 'DROPPED', 'PAUSED')
		  AND min(progress, ?4) >= (SELECT episode_count FROM anime
		                          WHERE id = ?3 AND episode_count > 0 AND coalesce(next_episode, 0) <= episode_count)`,
		today, now, animeID, episode); err != nil {
		return false, err
	}

	if _, err := tx.ExecContext(ctx,
		`DELETE FROM up_next WHERE anime_id = ? AND episode = ?`, animeID, episode); err != nil {
		return false, err
	}
	if _, err := tx.ExecContext(ctx, startsNow, animeID, episode); err != nil {
		return false, err
	}
	if _, err := tx.ExecContext(ctx,
		`UPDATE playback SET watched = 1, dismissed = 1, watched_at = ? WHERE anime_id = ? AND ep_key = ?`,
		now, animeID, strconv.Itoa(episode)); err != nil {
		return false, err
	}
	if err := setRewatch(ctx, tx, animeID, episode, false); err != nil {
		return false, err
	}

	n, _ := res.RowsAffected()
	if n > 0 {
		if _, err := tx.ExecContext(ctx, seenPlans, animeID, was.Progress, episode); err != nil {
			return false, err
		}
		if _, err := tx.ExecContext(ctx, `
			UPDATE playback SET dismissed = 1
			WHERE anime_id = ? AND dismissed = 0 AND `+numberedEpisode+` AND CAST(ep_key AS INTEGER) <= ?`,
			animeID, episode); err != nil {
			return false, err
		}
	}
	return n > 0, tx.Commit()
}

const numberedEpisode = `ep_key GLOB '[1-9]*' AND ep_key NOT GLOB '*[^0-9]*'`

func listProgress(ctx context.Context, tx *sql.Tx, animeID int) (at ListedEntry, listed bool, err error) {
	err = tx.QueryRowContext(ctx, `SELECT coalesce(status, ''), progress FROM list_entry WHERE anime_id = ?`, animeID).
		Scan(&at.Status, &at.Progress)
	if errors.Is(err, sql.ErrNoRows) {
		return ListedEntry{}, false, nil
	}
	return at, err == nil, err
}

func followProgress(ctx context.Context, tx *sql.Tx, animeID int, was ListedEntry, at int64) error {
	now, listed, err := listProgress(ctx, tx, animeID)
	before, after := was.Progress, now.Progress
	if err != nil || !listed || after == before {
		return err
	}
	if after < before {
		if err := endRewatches(ctx, tx, animeID, now.Status == StatusRepeating && was.Status != StatusRepeating); err != nil {
			return err
		}
		_, err = tx.ExecContext(ctx, `
			WITH fresh(yes) AS (SELECT EXISTS (SELECT 1 FROM list_entry WHERE anime_id = ?1 AND status = 'REPEATING'))
			UPDATE playback SET watched = 0, dismissed = 0,
			    position_s = CASE WHEN watched = 1 OR (SELECT yes FROM fresh) THEN 0 ELSE position_s END,
			    played_s = CASE WHEN watched = 1 OR (SELECT yes FROM fresh) THEN 0 ELSE played_s END
			WHERE anime_id = ?1 AND (watched = 1 OR dismissed = 1)
			  AND `+numberedEpisode+` AND CAST(ep_key AS INTEGER) > ?2`, animeID, after)
		return err
	}
	if _, err := tx.ExecContext(ctx, seenPlans, animeID, before, after); err != nil {
		return err
	}
	_, err = tx.ExecContext(ctx, `
		UPDATE playback SET dismissed = 1
		WHERE anime_id = ? AND dismissed = 0 AND `+numberedEpisode+`
		  AND CAST(ep_key AS INTEGER) > ? AND CAST(ep_key AS INTEGER) <= ? AND last_played_at <= ?`,
		animeID, before, after, at)
	return err
}

var ListStatuses = []string{"CURRENT", "COMPLETED", "PAUSED", "DROPPED", "PLANNING", "REPEATING"}

const (
	StatusCurrent   = "CURRENT"
	StatusRepeating = "REPEATING"
)

func ValidStatus(status string) bool {
	return slices.Contains(ListStatuses, status)
}

func (s *Store) DismissResume(ctx context.Context, animeID int, epKey string) error {
	if err := ensureAnime(ctx, s.w, animeID); err != nil {
		return err
	}
	_, err := s.w.ExecContext(ctx, `
		INSERT INTO playback (anime_id, ep_key, last_played_at, dismissed)
		VALUES (?, ?, 0, 1)
		ON CONFLICT(anime_id, ep_key) DO UPDATE SET dismissed = 1`, animeID, epKey)
	return err
}

func (s *Store) UndismissResume(ctx context.Context, animeID int, epKey string) error {
	_, err := s.w.ExecContext(ctx,
		`UPDATE playback SET dismissed = 0 WHERE anime_id = ? AND ep_key = ?`, animeID, epKey)
	return err
}

func (s *Store) Unwatch(ctx context.Context, animeID, episode int) error {
	return s.UnwatchRun(ctx, animeID, episode, math.MaxInt32)
}

func (s *Store) UnwatchRun(ctx context.Context, animeID, episode, through int) error {
	if animeID == 0 || episode <= 0 {
		return nil
	}
	tx, err := s.w.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()

	if _, err := tx.ExecContext(ctx, `
		UPDATE list_entry SET
		    progress = min(progress, ?2),
		    completed_at = CASE WHEN status = 'COMPLETED' AND completed_from_repeat = 0 THEN NULL ELSE completed_at END,
		    repeat_count = repeat_count - CASE
		        WHEN status = 'COMPLETED' AND completed_from_repeat = 1 AND repeat_count > 0 THEN 1 ELSE 0 END,
		    repeat_undone = CASE
		        WHEN status = 'COMPLETED' AND completed_from_repeat = 1 AND repeat_count > 0 THEN repeat_count
		        ELSE repeat_undone END,
		    status = CASE
		        WHEN status = 'COMPLETED' AND completed_from_repeat = 1 THEN 'REPEATING'
		        WHEN status = 'COMPLETED' THEN 'CURRENT' ELSE status END,
		    completed_from_repeat = 0, progress_before = NULL,
		    local_updated_at = max(?3, local_updated_at + 1), dirty = 1
		WHERE anime_id = ?1 AND (progress > ?2 OR status = 'COMPLETED') AND progress <= ?4`,
		animeID, episode-1, time.Now().Unix(), through); err != nil {
		return err
	}
	if _, err := tx.ExecContext(ctx, `
		UPDATE playback SET watched = 0, position_s = 0, played_s = 0, dismissed = 0
		WHERE anime_id = ? AND ep_key GLOB '[0-9]*' AND CAST(ep_key AS INTEGER) BETWEEN ? AND ?`,
		animeID, episode, through); err != nil {
		return err
	}
	if err := endRewatches(ctx, tx, animeID, false); err != nil {
		return err
	}
	return tx.Commit()
}

func (s *Store) SetScore(ctx context.Context, animeID, score int) error {
	if animeID == 0 || score < 0 || score > 100 {
		return nil
	}
	if err := s.EnsureAnime(ctx, animeID); err != nil {
		return err
	}
	_, err := s.w.ExecContext(ctx, `
		INSERT INTO list_entry (id, anime_id, status, progress, score, remote_updated_at, local_updated_at, dirty, added_at)
		VALUES ((SELECT min(coalesce(min(id), 0), 0) - 1 FROM list_entry), ?, 'PLANNING', 0, ?, 0, ?, 1, unixepoch())
		ON CONFLICT(anime_id) DO UPDATE SET
		    score = excluded.score,
		    score_cleared = CASE WHEN excluded.score = 0 THEN 1 ELSE 0 END,
		    local_updated_at = max(excluded.local_updated_at, list_entry.local_updated_at + 1),
		    dirty = 1`,
		animeID, score, time.Now().Unix())
	return err
}

type RemoteEntry struct {
	AnimeID  int
	Status   string
	Progress int
	Score    int
	Repeat   int
	Finished string
	Updated  time.Time

	Since int64
}

func (s *Store) ApplyRemote(ctx context.Context, r RemoteEntry) (bool, error) {
	if r.AnimeID == 0 {
		return false, nil
	}
	if r.Status != "" && !ValidStatus(r.Status) {
		r.Status = ""
	}
	if err := s.EnsureAnime(ctx, r.AnimeID); err != nil {
		return false, err
	}

	var finished, switched any
	if r.Status == "COMPLETED" {
		finished = nullable(r.Finished)
		day := r.Updated
		if day.IsZero() {
			day = time.Now()
		}
		switched = cmp.Or(r.Finished, day.Local().Format("2006-01-02"))
	}
	tx, err := s.w.BeginTx(ctx, nil)
	if err != nil {
		return false, err
	}
	defer tx.Rollback()
	before, listed, err := listProgress(ctx, tx, r.AnimeID)
	if err != nil {
		return false, err
	}
	res, err := tx.ExecContext(ctx, `
		INSERT INTO list_entry (id, anime_id, status, progress, score, repeat_count, completed_at,
		                        remote_updated_at, local_updated_at, dirty)
		VALUES ((SELECT min(coalesce(min(id), 0), 0) - 1 FROM list_entry), ?1, nullif(?2, ''), ?3, ?4, ?5, ?6, 0, ?7, 1)
		ON CONFLICT(anime_id) DO UPDATE SET
		    completed_from_repeat = CASE WHEN coalesce(nullif(?2, ''), list_entry.status) IS list_entry.status
		        THEN list_entry.completed_from_repeat ELSE 0 END,
		    status = coalesce(nullif(?2, ''), list_entry.status),
		    progress = ?3, score = ?4, repeat_count = ?5,
		    repeat_undone = CASE WHEN ?5 > list_entry.repeat_count THEN 0 ELSE list_entry.repeat_undone END,
		    score_cleared = CASE WHEN ?4 = 0 AND list_entry.score > 0 THEN 1 WHEN ?4 > 0 THEN 0 ELSE list_entry.score_cleared END,
		    completed_at = CASE
		        WHEN list_entry.status IN ('COMPLETED', 'REPEATING') AND list_entry.completed_at IS NOT NULL THEN list_entry.completed_at
		        WHEN list_entry.status = 'COMPLETED' THEN ?6
		        ELSE coalesce(?9, list_entry.completed_at) END,
		    progress_before = NULL,
		    local_updated_at = max(?7, list_entry.local_updated_at + 1), dirty = 1
		WHERE list_entry.local_updated_at <= ?8`,
		r.AnimeID, r.Status, r.Progress, r.Score, r.Repeat, finished, time.Now().Unix(), r.Since, switched)
	if err != nil {
		return false, err
	}
	n, _ := res.RowsAffected()
	if n > 0 && listed {
		at := r.Updated
		if at.IsZero() {
			at = time.Now()
		}
		if err := followProgress(ctx, tx, r.AnimeID, before, at.Unix()); err != nil {
			return false, err
		}
	}
	return n > 0, tx.Commit()
}

func (s *Store) SetListStatus(ctx context.Context, animeID int, status string, score int) error {
	if animeID == 0 || status == "" {
		return nil
	}
	if err := s.EnsureAnime(ctx, animeID); err != nil {
		return err
	}

	now := time.Now().Unix()
	today := time.Now().Format("2006-01-02")

	var completed any
	if status == "COMPLETED" {
		completed = today
	}

	tx, err := s.w.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()

	var previous sql.NullString
	var seen int
	if err := tx.QueryRowContext(ctx,
		`SELECT status, progress FROM list_entry WHERE anime_id = ?`, animeID).Scan(&previous, &seen); err != nil && !errors.Is(err, sql.ErrNoRows) {
		return err
	}
	starting := status == StatusRepeating && previous.String != StatusRepeating
	rewatched := status == "COMPLETED" && previous.String == StatusRepeating
	finishing, cancelled := rewatched && seen > 0, rewatched && seen == 0

	var all int
	if status == "COMPLETED" && previous.String != "COMPLETED" {
		if err := tx.QueryRowContext(ctx, `
			SELECT coalesce(episode_count, 0) FROM anime
			WHERE id = ? AND coalesce(status, '') NOT IN ('RELEASING', 'NOT_YET_RELEASED')`, animeID).
			Scan(&all); err != nil && !errors.Is(err, sql.ErrNoRows) {
			return err
		}
	}

	if _, err := tx.ExecContext(ctx, `
		INSERT INTO list_entry (id, anime_id, status, progress, progress_before, score, completed_at,
		                        remote_updated_at, local_updated_at, dirty, added_at)
		VALUES ((SELECT min(coalesce(min(id), 0), 0) - 1 FROM list_entry), ?1, ?2, ?8, CASE WHEN ?8 > 0 THEN 0 END,
		        CASE WHEN ?3 < 0 THEN 0 ELSE ?3 END, ?4, 0, ?5, 1, unixepoch())
		ON CONFLICT(anime_id) DO UPDATE SET
		    status = excluded.status,
		    progress = CASE
		        WHEN ?6 THEN 0
		        WHEN list_entry.status = 'COMPLETED' AND excluded.status <> 'COMPLETED'
		            THEN coalesce(list_entry.progress_before, list_entry.progress)
		        ELSE max(list_entry.progress, ?8) END,
		    progress_before = CASE
		        WHEN list_entry.status = 'COMPLETED' AND excluded.status = 'COMPLETED' THEN list_entry.progress_before
		        WHEN ?8 > list_entry.progress AND NOT ?9 THEN list_entry.progress END,
		    score = CASE WHEN ?3 < 0 THEN list_entry.score ELSE ?3 END,
		    score_cleared = CASE WHEN ?3 = 0 THEN 1 WHEN ?3 > 0 THEN 0 ELSE list_entry.score_cleared END,
		    repeat_count = list_entry.repeat_count + CASE WHEN ?7 THEN 1 ELSE 0 END,
		    repeat_undone = CASE WHEN ?7 THEN 0 ELSE list_entry.repeat_undone END,
		    completed_from_repeat = CASE WHEN ?7 THEN 1 WHEN excluded.status IS list_entry.status
		        THEN list_entry.completed_from_repeat ELSE 0 END,
		    completed_at = CASE
		        WHEN list_entry.status = 'COMPLETED' AND excluded.status NOT IN ('COMPLETED', 'REPEATING')
		            AND list_entry.progress_before IS NOT NULL AND list_entry.completed_from_repeat = 0 THEN NULL
		        WHEN list_entry.status IN ('COMPLETED', 'REPEATING') AND list_entry.completed_at IS NOT NULL THEN list_entry.completed_at
		        ELSE coalesce(excluded.completed_at, list_entry.completed_at) END,
		    local_updated_at = max(excluded.local_updated_at, list_entry.local_updated_at + 1),
		    dirty = 1`,
		animeID, status, score, completed, now, starting, finishing, all, cancelled); err != nil {
		return err
	}

	if starting {
		if _, err := tx.ExecContext(ctx,
			`UPDATE playback SET watched = 0, position_s = 0, played_s = 0, dismissed = 0 WHERE anime_id = ?`, animeID); err != nil {
			return err
		}
	}
	if status == "COMPLETED" && previous.String != "COMPLETED" {
		if _, err := tx.ExecContext(ctx, seenPlans, animeID, seen, all); err != nil {
			return err
		}
		if _, err := tx.ExecContext(ctx, `UPDATE playback SET dismissed = 1 WHERE anime_id = ?`, animeID); err != nil {
			return err
		}
	}
	if status == StatusCurrent && previous.String == "COMPLETED" {
		if _, err := tx.ExecContext(ctx, `
			UPDATE playback SET dismissed = 0
			WHERE anime_id = ?1 AND `+numberedEpisode+`
			  AND CAST(ep_key AS INTEGER) > (SELECT progress FROM list_entry WHERE anime_id = ?1)`, animeID); err != nil {
			return err
		}
	}
	if err := endRewatches(ctx, tx, animeID, starting); err != nil {
		return err
	}
	return tx.Commit()
}

func (s *Store) DirtyEntries(ctx context.Context, limit int) ([]DirtyEntry, error) {
	rows, err := s.r.QueryContext(ctx, `
		SELECT e.id, e.anime_id, coalesce(e.status, ''), e.progress,
		       coalesce(a.episode_count, 0),
		       coalesce(e.started_at, ''), coalesce(e.completed_at, ''), e.repeat_count, e.score,
		       e.score_cleared, e.dirty, e.local_updated_at
		FROM list_entry e
		LEFT JOIN anime a ON a.id = e.anime_id
		WHERE e.dirty = 1 AND e.anime_id > 0
		ORDER BY e.anilist_failed_at, e.local_updated_at
		LIMIT ?`, clampLimit(limit, 25, 200))
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	var out []DirtyEntry
	for rows.Next() {
		var d DirtyEntry
		if err := rows.Scan(&d.ID, &d.AnimeID, &d.Status, &d.Progress,
			&d.Episodes, &d.StartedAt, &d.CompletedAt, &d.Repeat, &d.Score,
			&d.ScoreCleared, &d.Dirty, &d.Changed); err != nil {
			return nil, err
		}
		out = append(out, d)
	}
	return out, rows.Err()
}

func (s *Store) ClearDirtyAt(ctx context.Context, animeID, remoteID, remoteUpdatedAt int, changed int64) error {
	_, err := s.w.ExecContext(ctx, `
		UPDATE list_entry
		SET dirty = CASE WHEN local_updated_at <= ?1 THEN 0 ELSE dirty END,
		    score_cleared = CASE WHEN local_updated_at <= ?1 THEN 0 ELSE score_cleared END,
		    anilist_failed_at = 0,
		    remote_updated_at = ?2, id = coalesce(nullif(?3, 0), id)
		WHERE anime_id = ?4`, changed, remoteUpdatedAt, remoteID, animeID)
	return err
}

func (s *Store) PushFailed(ctx context.Context, tracker string, animeID int) error {
	column := "anilist_failed_at"
	if tracker == "mal" {
		column = "mal_failed_at"
	}
	_, err := s.w.ExecContext(ctx, `UPDATE list_entry SET `+column+` = ? WHERE anime_id = ?`, time.Now().Unix(), animeID)
	return err
}

func (s *Store) ListProgress(ctx context.Context) (map[int]int, error) {
	entries, err := s.ListEntries(ctx)
	if err != nil {
		return nil, err
	}
	out := make(map[int]int, len(entries))
	for id, e := range entries {
		out[id] = e.Progress
	}
	return out, nil
}

type ListedEntry struct {
	Status   string
	Progress int
}

func (s *Store) ListEntries(ctx context.Context) (map[int]ListedEntry, error) {
	rows, err := s.r.QueryContext(ctx,
		`SELECT anime_id, coalesce(status, ''), progress FROM list_entry`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	out := make(map[int]ListedEntry, 512)
	for rows.Next() {
		var id int
		var e ListedEntry
		if err := rows.Scan(&id, &e.Status, &e.Progress); err != nil {
			return nil, err
		}
		out[id] = e
	}
	return out, rows.Err()
}

func (s *Store) ListEntry(ctx context.Context, animeID int) (DirtyEntry, error) {
	var d DirtyEntry
	err := s.r.QueryRowContext(ctx, `
		SELECT e.id, e.anime_id, coalesce(e.status,''), e.progress,
		       coalesce(a.episode_count, 0), coalesce(e.started_at,''), coalesce(e.completed_at,''),
		       e.repeat_count, e.repeat_undone, e.score, e.score_cleared, e.dirty, e.local_updated_at, e.remote_updated_at
		FROM list_entry e
		LEFT JOIN anime a ON a.id = e.anime_id
		WHERE e.anime_id = ?`, animeID).Scan(
		&d.ID, &d.AnimeID, &d.Status, &d.Progress, &d.Episodes, &d.StartedAt, &d.CompletedAt, &d.Repeat, &d.Undone, &d.Score,
		&d.ScoreCleared, &d.Dirty, &d.Changed, &d.RemoteUpdated)
	if errors.Is(err, sql.ErrNoRows) {
		return DirtyEntry{}, nil
	}
	return d, err
}

func (s *Store) RemoveListEntry(ctx context.Context, animeID int) error {
	tx, err := s.w.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	for _, q := range []string{
		`DELETE FROM list_entry WHERE anime_id = ?`,
		`DELETE FROM tracker_push WHERE anime_id = ?`,
		`DELETE FROM anime_pref WHERE anime_id = ?
		 AND (key = 'autodownload.enabled' AND value = 'true' OR key = 'autodownload.want')`,
	} {
		if _, err := tx.ExecContext(ctx, q, animeID); err != nil {
			return err
		}
	}
	if err := endRewatches(ctx, tx, animeID, false); err != nil {
		return err
	}
	if err := tx.Commit(); err != nil {
		return err
	}
	return s.SetFollow(ctx, animeID, false)
}
