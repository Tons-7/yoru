package store

import (
	"cmp"
	"context"
	"database/sql"
	"errors"
	"slices"
	"strconv"
	"time"
)

type TrackerEntry struct {
	AnimeID   int
	RemoteID  int
	Status    string
	Progress  int
	Episodes  int
	Repeat    int
	Undone    int
	Score     int
	LastScore int
}

const AniListTracker = "anilist"

const rememberPushed = `
	INSERT INTO tracker_push (tracker, anime_id, progress, status, score, repeat_count, pushed_at)
	VALUES (?, ?, ?, ?, ?, ?, ?)
	ON CONFLICT(tracker, anime_id) DO UPDATE SET
	    progress = excluded.progress,
	    status = excluded.status,
	    score = excluded.score,
	    repeat_count = excluded.repeat_count,
	    pushed_at = excluded.pushed_at`

func (s *Store) TakeRemote(ctx context.Context, e Entry, changed int64) error {
	tx, err := s.w.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	var now int64
	err = tx.QueryRowContext(ctx, `SELECT local_updated_at FROM list_entry WHERE anime_id = ?`, e.AnimeID).Scan(&now)
	if errors.Is(err, sql.ErrNoRows) || err == nil && now != changed {
		return nil
	}
	if err != nil {
		return err
	}
	if _, err := takeEntry(ctx, tx, upsertEntryBase, e); err != nil {
		return err
	}
	if _, err := tx.ExecContext(ctx,
		`UPDATE list_entry SET score_cleared = 0, anilist_failed_at = 0 WHERE anime_id = ?`, e.AnimeID); err != nil {
		return err
	}
	return tx.Commit()
}

func takeEntry(ctx context.Context, tx *sql.Tx, statement string, e Entry) (bool, error) {
	now := time.Now().Unix()
	before, listed, err := listProgress(ctx, tx, e.AnimeID)
	if err != nil {
		return false, err
	}
	res, err := tx.ExecContext(ctx, statement,
		e.ID, e.AnimeID, e.Status, e.Progress, e.Score, e.Repeat, e.Notes,
		boolInt(e.Private), boolInt(e.Hidden),
		nullable(e.StartedAt), nullable(e.CompletedAt), e.UpdatedAt, cmp.Or(int64(e.UpdatedAt), now))
	if err != nil {
		return false, err
	}
	if n, _ := res.RowsAffected(); n == 0 {
		return false, nil
	}
	if listed {
		if err := followProgress(ctx, tx, e.AnimeID, before, cmp.Or(int64(e.UpdatedAt), now)); err != nil {
			return false, err
		}
	}
	status := ""
	if e.Status != nil {
		status = *e.Status
	}
	_, err = tx.ExecContext(ctx, rememberPushed, AniListTracker, e.AnimeID, e.Progress, status, e.Score, e.Repeat, now)
	return true, err
}

func (s *Store) TakeMerged(ctx context.Context, d DirtyEntry) (bool, error) {
	tx, err := s.w.BeginTx(ctx, nil)
	if err != nil {
		return false, err
	}
	defer tx.Rollback()
	before, _, err := listProgress(ctx, tx, d.AnimeID)
	if err != nil {
		return false, err
	}
	res, err := tx.ExecContext(ctx, `
		UPDATE list_entry
		SET status = nullif(?1, ''), progress = ?2, score = ?3, repeat_count = ?4, completed_at = nullif(?5, ''),
		    repeat_undone = CASE WHEN ?4 > repeat_count THEN 0 ELSE repeat_undone END,
		    progress_before = NULL
		WHERE anime_id = ?6 AND local_updated_at = ?7`,
		d.Status, d.Progress, d.Score, d.Repeat, d.CompletedAt, d.AnimeID, d.Changed)
	if err != nil {
		return false, err
	}
	n, _ := res.RowsAffected()
	if n > 0 {
		if err := followProgress(ctx, tx, d.AnimeID, before, d.Changed); err != nil {
			return false, err
		}
	}
	return n > 0, tx.Commit()
}

const sharesMALID = `
	SELECT 1 FROM list_entry o JOIN anime oa ON oa.id = o.anime_id
	WHERE oa.mal_id = a.mal_id AND o.anime_id <> e.anime_id
	  AND (o.local_updated_at > e.local_updated_at OR (o.local_updated_at = e.local_updated_at AND o.anime_id < e.anime_id))`

const pendingMAL = `
	SELECT e.anime_id, a.mal_id, coalesce(e.status, ''), e.progress,
	       coalesce(a.episode_count, 0), e.repeat_count, e.repeat_undone, e.score, coalesce(p.score, 0)
	FROM list_entry e
	JOIN anime a ON a.id = e.anime_id
	LEFT JOIN tracker_push p ON p.tracker = ? AND p.anime_id = e.anime_id
	WHERE a.mal_id IS NOT NULL AND a.mal_id > 0
	  AND (?2 = 0 OR e.anime_id = ?2)
	  AND NOT EXISTS (` + sharesMALID + `)
	  AND (?4 OR p.anime_id IS NOT NULL)
	  AND (p.anime_id IS NULL
	       OR p.progress <> e.progress
	       OR p.status <> coalesce(e.status, '')
	       OR p.score <> e.score
	       OR (p.repeat_count >= 0 AND e.repeat_count > p.repeat_count)
	       OR (p.repeat_count = e.repeat_undone AND e.repeat_count = e.repeat_undone - 1))
	  AND NOT (coalesce(e.status, '') = '' AND e.progress = 0)
	ORDER BY e.mal_failed_at, e.local_updated_at
	LIMIT ?3`

func (s *Store) HandOverMAL(ctx context.Context, tracker string, animeID int) (bool, error) {
	const others = `
		FROM list_entry o
		JOIN anime oa ON oa.id = o.anime_id
		JOIN anime a  ON a.id = ?2 AND a.mal_id = oa.mal_id
		LEFT JOIN tracker_push p ON p.tracker = ?1 AND p.anime_id = a.id
		WHERE o.anime_id <> ?2 AND (coalesce(o.status, '') <> '' OR o.progress > 0)`
	var shared int
	if err := s.r.QueryRowContext(ctx, `SELECT count(*)`+others, tracker, animeID).Scan(&shared); err != nil || shared == 0 {
		return false, err
	}
	_, err := s.w.ExecContext(ctx, `
		INSERT INTO tracker_push (tracker, anime_id, progress, status, score, repeat_count, pushed_at)
		SELECT ?1, o.anime_id, p.progress, p.status, p.score, p.repeat_count, p.pushed_at`+others+` AND p.anime_id IS NOT NULL
		ON CONFLICT(tracker, anime_id) DO UPDATE SET
		    progress = excluded.progress, status = excluded.status,
		    score = excluded.score, repeat_count = excluded.repeat_count, pushed_at = excluded.pushed_at
		WHERE excluded.pushed_at > tracker_push.pushed_at`, tracker, animeID)
	return true, err
}

func (s *Store) PendingMALPush(ctx context.Context, tracker string, animeID int) (TrackerEntry, error) {
	var e TrackerEntry
	err := s.r.QueryRowContext(ctx, pendingMAL, tracker, animeID, 1, true).Scan(
		&e.AnimeID, &e.RemoteID, &e.Status, &e.Progress, &e.Episodes, &e.Repeat, &e.Undone, &e.Score, &e.LastScore)
	if errors.Is(err, sql.ErrNoRows) {
		return TrackerEntry{}, nil
	}
	return e, err
}

func (s *Store) PendingMALPushes(ctx context.Context, tracker string, limit int) ([]TrackerEntry, error) {
	pulled, _ := s.Setting(ctx, tracker+".pulled_at")
	rows, err := s.r.QueryContext(ctx, pendingMAL, tracker, 0, clampLimit(limit, 25, 200), pulled != "")
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	var out []TrackerEntry
	for rows.Next() {
		var e TrackerEntry
		if err := rows.Scan(&e.AnimeID, &e.RemoteID, &e.Status, &e.Progress, &e.Episodes, &e.Repeat, &e.Undone, &e.Score, &e.LastScore); err != nil {
			return nil, err
		}
		out = append(out, e)
	}
	return out, rows.Err()
}

func (s *Store) ForgetPushed(ctx context.Context, tracker string) error {
	if _, err := s.w.ExecContext(ctx, `DELETE FROM tracker_push WHERE tracker = ?`, tracker); err != nil {
		return err
	}
	_, err := s.w.ExecContext(ctx, `DELETE FROM setting WHERE key = ?`, tracker+".pulled_at")
	s.settingsChanged()
	return err
}

func (s *Store) Pulled(ctx context.Context, tracker string) error {
	return s.SetSetting(ctx, tracker+".pulled_at", strconv.FormatInt(time.Now().Unix(), 10))
}

func (s *Store) MarkPushed(ctx context.Context, tracker string, animeID, progress int, status string, score, repeat int) error {
	_, err := s.w.ExecContext(ctx, rememberPushed, tracker, animeID, progress, status, score, repeat, time.Now().Unix())
	if err == nil && tracker == "mal" {
		_, err = s.w.ExecContext(ctx, `UPDATE list_entry SET mal_failed_at = 0 WHERE anime_id = ? AND mal_failed_at <> 0`, animeID)
	}
	return err
}

func (s *Store) Pushed(ctx context.Context, tracker string, animeID int) (TrackerEntry, bool, error) {
	var e TrackerEntry
	err := s.r.QueryRowContext(ctx, `
		SELECT anime_id, progress, status, score, repeat_count FROM tracker_push
		WHERE tracker = ? AND anime_id = ?`, tracker, animeID).
		Scan(&e.AnimeID, &e.Progress, &e.Status, &e.Score, &e.Repeat)
	if errors.Is(err, sql.ErrNoRows) {
		return TrackerEntry{}, false, nil
	}
	return e, err == nil, err
}

func (s *Store) SeedPushed(ctx context.Context, tracker string, entries []TrackerEntry) (int, error) {
	if len(entries) == 0 {
		return 0, nil
	}

	tx, err := s.w.BeginTx(ctx, nil)
	if err != nil {
		return 0, err
	}
	defer tx.Rollback()

	stmt, err := tx.PrepareContext(ctx, rememberPushed)
	if err != nil {
		return 0, err
	}
	defer stmt.Close()

	now := time.Now().Unix()
	var n int
	for _, e := range entries {
		if e.AnimeID == 0 {
			continue
		}
		if _, err := stmt.ExecContext(ctx, tracker, e.AnimeID, e.Progress, e.Status, e.Score, e.Repeat, now); err != nil {
			return n, err
		}
		n++
	}
	return n, tx.Commit()
}

func (s *Store) AniListIDsForMAL(ctx context.Context, malIDs []int) (map[int]int, error) {
	out := make(map[int]int, len(malIDs))
	if len(malIDs) == 0 {
		return out, nil
	}

	wanted := make(map[int]bool, len(malIDs))
	for _, id := range malIDs {
		wanted[id] = true
	}

	candidates := map[int][]int{}
	for _, query := range []string{
		`SELECT mal_id, anime_id FROM corpus_anime WHERE mal_id IS NOT NULL`,
		`SELECT mal_id, id FROM anime WHERE mal_id IS NOT NULL`,
	} {
		rows, err := s.r.QueryContext(ctx, query)
		if err != nil {
			return nil, err
		}
		for rows.Next() {
			var malID, animeID int
			if err := rows.Scan(&malID, &animeID); err != nil {
				rows.Close()
				return nil, err
			}
			if wanted[malID] && !slices.Contains(candidates[malID], animeID) {
				candidates[malID] = append(candidates[malID], animeID)
			}
		}
		err = rows.Err()
		rows.Close()
		if err != nil {
			return nil, err
		}
	}

	for malID, ids := range candidates {
		if len(ids) == 1 {
			out[malID] = ids[0]
			continue
		}
		pick, err := s.speaksForMAL(ctx, ids)
		if err != nil {
			return nil, err
		}
		out[malID] = pick
	}
	return out, nil
}

func (s *Store) speaksForMAL(ctx context.Context, ids []int) (int, error) {
	slices.SortFunc(ids, func(a, b int) int {
		if (a > 0) != (b > 0) {
			if a > 0 {
				return -1
			}
			return 1
		}
		return a - b
	})
	pick, best := ids[0], int64(-1)
	for _, id := range ids {
		var changed int64
		err := s.r.QueryRowContext(ctx, `SELECT local_updated_at FROM list_entry WHERE anime_id = ?`, id).Scan(&changed)
		if errors.Is(err, sql.ErrNoRows) {
			continue
		}
		if err != nil {
			return 0, err
		}
		if changed > best {
			pick, best = id, changed
		}
	}
	return pick, nil
}
