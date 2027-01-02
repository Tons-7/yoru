package store

import (
	"context"
	"database/sql"
	"errors"
	"strconv"
	"time"
)

type BeforeMark struct {
	Listed      bool   `json:"listed,omitempty"`
	Status      string `json:"status,omitempty"`
	Progress    int    `json:"progress"`
	StartedAt   string `json:"startedAt,omitempty"`
	CompletedAt string `json:"completedAt,omitempty"`
	Repeat      int    `json:"repeat,omitempty"`
	FromRepeat  bool   `json:"fromRepeat,omitempty"`
	Raised      *int   `json:"raised,omitempty"`
	Followed    bool   `json:"followed,omitempty"`
	Watched     bool   `json:"watched,omitempty"`
	Dismissed   bool   `json:"dismissed,omitempty"`
	Rewatch     bool   `json:"rewatch,omitempty"`
	UpNext      []int  `json:"upNext,omitempty"`
	Place       int    `json:"place,omitempty"`
	Begun       []int  `json:"begun,omitempty"`

	Later []PlannedEpisode `json:"later,omitempty"`
}

func (s *Store) BeforeMark(ctx context.Context, animeID, episode int) (BeforeMark, error) {
	b := BeforeMark{Listed: true}
	err := s.r.QueryRowContext(ctx, `
		SELECT coalesce(status, ''), progress, coalesce(started_at, ''), coalesce(completed_at, ''),
		       repeat_count, completed_from_repeat, progress_before
		FROM list_entry WHERE anime_id = ?`, animeID).Scan(
		&b.Status, &b.Progress, &b.StartedAt, &b.CompletedAt, &b.Repeat, &b.FromRepeat, &b.Raised)
	if errors.Is(err, sql.ErrNoRows) {
		b.Listed = false
	} else if err != nil {
		return BeforeMark{}, err
	}
	err = s.r.QueryRowContext(ctx, `SELECT watched, dismissed FROM playback WHERE anime_id = ? AND ep_key = ?`,
		animeID, strconv.Itoa(episode)).Scan(&b.Watched, &b.Dismissed)
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return BeforeMark{}, err
	}
	if err := s.r.QueryRowContext(ctx, `
		SELECT EXISTS (SELECT 1 FROM follow WHERE anime_id = ?1),
		       (SELECT count(DISTINCT anime_id) FROM up_next
		        WHERE show_pos < (SELECT min(show_pos) FROM up_next WHERE anime_id = ?1)),
		       EXISTS (SELECT 1 FROM cache_entry c
		               JOIN episode_file f ON f.info_hash = c.info_hash AND f.file_index = c.file_index
		               WHERE c.rewatch = 1 AND f.anime_id = ?1 AND f.ep_key = ?2)`,
		animeID, strconv.Itoa(episode)).Scan(&b.Followed, &b.Place, &b.Rewatch); err != nil {
		return BeforeMark{}, err
	}
	if b.Begun, err = s.numbers(ctx, `
		SELECT CAST(ep_key AS INTEGER) FROM playback
		WHERE anime_id = ? AND dismissed = 0 AND `+numberedEpisode+` AND CAST(ep_key AS INTEGER) < ?`, animeID, episode); err != nil {
		return BeforeMark{}, err
	}
	if b.Later, err = s.plansSeen(ctx, animeID, b.Progress, episode); err != nil {
		return BeforeMark{}, err
	}
	b.UpNext, err = s.queuedEpisodes(ctx, animeID)
	return b, err
}

func (s *Store) queuedEpisodes(ctx context.Context, animeID int) ([]int, error) {
	return s.numbers(ctx, `SELECT episode FROM up_next WHERE anime_id = ? ORDER BY episode`, animeID)
}

func (s *Store) numbers(ctx context.Context, query string, args ...any) ([]int, error) {
	rows, err := s.r.QueryContext(ctx, query, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []int
	for rows.Next() {
		var n int
		if err := rows.Scan(&n); err != nil {
			return nil, err
		}
		out = append(out, n)
	}
	return out, rows.Err()
}

const finishedARewatch = `?2 = 'REPEATING' AND status = 'COMPLETED' AND completed_from_repeat = 1 AND repeat_count > ?6`

func (s *Store) UndoMark(ctx context.Context, animeID, episode int, b BeforeMark) error {
	if animeID == 0 || episode <= 0 {
		return nil
	}
	tx, err := s.w.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()

	now := time.Now().Unix()
	if b.Listed {
		_, err = tx.ExecContext(ctx, `
			UPDATE list_entry SET
			    status = ?2, progress = min(progress, ?3), started_at = ?4, completed_at = ?5,
			    repeat_count = repeat_count - CASE WHEN `+finishedARewatch+` THEN 1 ELSE 0 END,
			    repeat_undone = CASE WHEN `+finishedARewatch+` THEN repeat_count ELSE repeat_undone END,
			    completed_from_repeat = ?7, progress_before = ?8,
			    local_updated_at = max(?9, local_updated_at + 1), dirty = 1
			WHERE anime_id = ?1`,
			animeID, nullable(b.Status), b.Progress, nullable(b.StartedAt), nullable(b.CompletedAt),
			b.Repeat, b.FromRepeat, b.Raised, now)
	} else {
		_, err = tx.ExecContext(ctx, `
			UPDATE list_entry SET progress = 0, local_updated_at = max(?2, local_updated_at + 1), dirty = 1
			WHERE anime_id = ?1`, animeID, now)
	}
	if err != nil {
		return err
	}
	if _, err := tx.ExecContext(ctx,
		`UPDATE playback SET watched = ?, dismissed = ? WHERE anime_id = ? AND ep_key = ?`,
		b.Watched, b.Dismissed, animeID, strconv.Itoa(episode)); err != nil {
		return err
	}
	for _, n := range b.Begun {
		if _, err := tx.ExecContext(ctx,
			`UPDATE playback SET dismissed = 0 WHERE anime_id = ? AND ep_key = ?`, animeID, strconv.Itoa(n)); err != nil {
			return err
		}
	}
	if err := endRewatches(ctx, tx, animeID, false); err != nil {
		return err
	}
	if b.Rewatch {
		if err := setRewatch(ctx, tx, animeID, episode, true); err != nil {
			return err
		}
	}
	if err := planAgain(ctx, tx, animeID, b.Later); err != nil {
		return err
	}
	if err := tx.Commit(); err != nil {
		return err
	}
	return s.backInUpNext(ctx, animeID, b)
}

func (s *Store) backInUpNext(ctx context.Context, animeID int, b BeforeMark) error {
	if len(b.UpNext) == 0 {
		return nil
	}
	still, err := s.queuedEpisodes(ctx, animeID)
	if err != nil {
		return err
	}
	for _, n := range b.UpNext {
		if _, err := s.AddUpNext(ctx, animeID, n); err != nil {
			return err
		}
	}
	if len(still) > 0 {
		return nil
	}
	return s.MoveUpNext(ctx, animeID, b.Place)
}
