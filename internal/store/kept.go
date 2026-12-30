package store

import (
	"context"
	"database/sql"
	"errors"
	"time"
)

type Kept struct {
	AnimeID   int
	Listed    bool
	Favourite bool
	entry     keptEntry
	playback  map[string]keptPlay
	rewatches []int
	upNext    []int
	place     int
	followed  bool
	prefs     map[string]string
}

type keptEntry struct {
	Status      sql.NullString
	Progress    int
	Score       int
	Cleared     int
	Repeat      int
	Undone      int
	FromRepeat  int
	Raised      sql.NullInt64
	StartedAt   sql.NullString
	CompletedAt sql.NullString
}

type keptPlay struct {
	Position, Played   float64
	PlayedAt           int64
	Watched, Dismissed int
}

func (s *Store) Keep(ctx context.Context, animeID int) (Kept, error) {
	k := Kept{AnimeID: animeID, Listed: true, playback: map[string]keptPlay{}}
	e := &k.entry
	err := s.r.QueryRowContext(ctx, `
		SELECT status, progress, score, score_cleared, repeat_count, repeat_undone, completed_from_repeat,
		       progress_before, started_at, completed_at
		FROM list_entry WHERE anime_id = ?`, animeID).Scan(&e.Status, &e.Progress, &e.Score, &e.Cleared, &e.Repeat,
		&e.Undone, &e.FromRepeat, &e.Raised, &e.StartedAt, &e.CompletedAt)
	if errors.Is(err, sql.ErrNoRows) {
		k.Listed, err = false, nil
	}
	if err != nil {
		return Kept{}, err
	}
	if err := s.r.QueryRowContext(ctx, `
		SELECT EXISTS (SELECT 1 FROM follow WHERE anime_id = ?1),
		       EXISTS (SELECT 1 FROM user_anime WHERE anime_id = ?1 AND favourite = 1),
		       (SELECT count(DISTINCT anime_id) FROM up_next
		        WHERE show_pos < (SELECT min(show_pos) FROM up_next WHERE anime_id = ?1))`,
		animeID).Scan(&k.followed, &k.Favourite, &k.place); err != nil {
		return Kept{}, err
	}
	if k.upNext, err = s.queuedEpisodes(ctx, animeID); err != nil {
		return Kept{}, err
	}
	if k.rewatches, err = s.numbers(ctx, `
		SELECT DISTINCT CAST(f.ep_key AS INTEGER) FROM cache_entry c
		JOIN torrent_file f ON f.info_hash = c.info_hash AND f.file_index = c.file_index
		WHERE c.rewatch = 1 AND f.anime_id = ?`, animeID); err != nil {
		return Kept{}, err
	}
	if k.prefs, err = s.AnimePrefs(ctx, animeID); err != nil {
		return Kept{}, err
	}
	rows, err := s.r.QueryContext(ctx, `
		SELECT ep_key, position_s, played_s, last_played_at, watched, dismissed
		FROM playback WHERE anime_id = ?`, animeID)
	if err != nil {
		return Kept{}, err
	}
	defer rows.Close()
	for rows.Next() {
		var key string
		var p keptPlay
		if err := rows.Scan(&key, &p.Position, &p.Played, &p.PlayedAt, &p.Watched, &p.Dismissed); err != nil {
			return Kept{}, err
		}
		k.playback[key] = p
	}
	return k, rows.Err()
}

func (k Kept) SameEntry(o Kept) bool {
	a, b := k.entry, o.entry
	return k.Listed == o.Listed && a.Status == b.Status && a.Progress == b.Progress &&
		a.Score == b.Score && a.Repeat == b.Repeat
}

func (s *Store) PutBack(ctx context.Context, k Kept) error {
	tx, err := s.w.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	e := k.entry
	if k.Listed {
		if _, err := tx.ExecContext(ctx, `
			UPDATE list_entry SET status = ?2, progress = ?3, score = ?4, score_cleared = ?5, repeat_count = ?6,
			    repeat_undone = CASE WHEN repeat_count > ?6 THEN repeat_count ELSE ?7 END,
			    completed_from_repeat = ?8, progress_before = ?9, started_at = ?10, completed_at = ?11,
			    local_updated_at = max(?12, local_updated_at + 1), dirty = 1
			WHERE anime_id = ?1`,
			k.AnimeID, e.Status, e.Progress, e.Score, e.Cleared, e.Repeat, e.Undone, e.FromRepeat, e.Raised,
			e.StartedAt, e.CompletedAt, time.Now().Unix()); err != nil {
			return err
		}
	}
	for key, p := range k.playback {
		if _, err := tx.ExecContext(ctx, `
			UPDATE playback SET position_s = ?, played_s = ?, watched = ?, dismissed = ?
			WHERE anime_id = ? AND ep_key = ? AND last_played_at = ?`,
			p.Position, p.Played, p.Watched, p.Dismissed, k.AnimeID, key, p.PlayedAt); err != nil {
			return err
		}
	}
	if err := endRewatches(ctx, tx, k.AnimeID, false); err != nil {
		return err
	}
	for _, episode := range k.rewatches {
		if err := setRewatch(ctx, tx, k.AnimeID, episode, true); err != nil {
			return err
		}
	}
	if err := tx.Commit(); err != nil {
		return err
	}
	if err := s.backInUpNext(ctx, k.AnimeID, BeforeMark{UpNext: k.upNext, Place: k.place}); err != nil {
		return err
	}
	return s.keepWishes(ctx, k)
}

func (s *Store) keepWishes(ctx context.Context, k Kept) error {
	for _, key := range []string{"autodownload.enabled", "autodownload.want"} {
		if k.prefs[key] == "" {
			continue
		}
		if err := s.SetAnimePref(ctx, k.AnimeID, key, k.prefs[key]); err != nil {
			return err
		}
	}
	if k.followed {
		return s.SetFollow(ctx, k.AnimeID, true)
	}
	return nil
}
