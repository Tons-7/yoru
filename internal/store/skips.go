package store

import (
	"context"
	"encoding/binary"
	"fmt"
	"time"

	"yoru/internal/player"
)

func (s *Store) OwnSkips(ctx context.Context, animeID, episode int) ([]player.SkipRange, error) {
	rows, err := s.r.QueryContext(ctx, `
		SELECT kind, start_s, end_s, source, coalesce(length_s, 0) FROM skip_own
		WHERE anime_id = ? AND episode = ? ORDER BY start_s`, animeID, episode)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []player.SkipRange
	for rows.Next() {
		var r player.SkipRange
		if err := rows.Scan(&r.Kind, &r.Start, &r.End, &r.Source, &r.Length); err != nil {
			return nil, err
		}
		out = append(out, r)
	}
	return out, rows.Err()
}

func (s *Store) SaveOwnSkip(ctx context.Context, animeID, episode int, r player.SkipRange) error {
	_, err := s.w.ExecContext(ctx, `
		INSERT INTO skip_own (anime_id, episode, kind, start_s, end_s, source, length_s) VALUES (?,?,?,?,?,?,nullif(?, 0.0))
		ON CONFLICT(anime_id, episode, kind, source) DO UPDATE SET
		    start_s = excluded.start_s, end_s = excluded.end_s, length_s = excluded.length_s`,
		animeID, episode, r.Kind, r.Start, r.End, r.Source, r.Length)
	return err
}

func (s *Store) ForgetMarks(ctx context.Context, animeID, episode int) error {
	tx, err := s.w.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if _, err := tx.ExecContext(ctx, `
		DELETE FROM skip_print WHERE anime_id = ? AND kind IN (
			SELECT kind FROM skip_own WHERE anime_id = ? AND episode = ? AND source = 'marked')`,
		animeID, animeID, episode); err != nil {
		return err
	}
	if _, err := tx.ExecContext(ctx, `DELETE FROM skip_own WHERE anime_id = ? AND episode = ? AND source = 'marked'`,
		animeID, episode); err != nil {
		return err
	}
	return tx.Commit()
}

func (s *Store) RejectSkip(ctx context.Context, skipID string) error {
	_, err := s.MarkShared(ctx, "wrong:"+skipID)
	return err
}

func rejectedFound(animeID, episode int, part string) string {
	return fmt.Sprintf("wrong-found:%d:%d:%s", animeID, episode, part)
}

func (s *Store) RejectFound(ctx context.Context, animeID, episode int, part string) error {
	if _, err := s.MarkShared(ctx, rejectedFound(animeID, episode, part)); err != nil {
		return err
	}
	_, err := s.w.ExecContext(ctx, `
		DELETE FROM skip_own WHERE anime_id = ? AND episode = ? AND kind = ? AND source = 'found'`, animeID, episode, part)
	return err
}

func (s *Store) FoundRejected(ctx context.Context, animeID, episode int, part string) bool {
	var n int
	err := s.r.QueryRowContext(ctx, `SELECT count(*) FROM skip_shared WHERE key = ?`, rejectedFound(animeID, episode, part)).Scan(&n)
	return err == nil && n > 0
}

func (s *Store) SkipPrint(ctx context.Context, animeID int, kind string) ([]uint32, bool) {
	var blob []byte
	err := s.r.QueryRowContext(ctx, `SELECT print FROM skip_print WHERE anime_id = ? AND kind = ?`, animeID, kind).Scan(&blob)
	if err != nil || len(blob) < 4 {
		return nil, false
	}
	out := make([]uint32, len(blob)/4)
	for i := range out {
		out[i] = binary.LittleEndian.Uint32(blob[i*4:])
	}
	return out, true
}

func (s *Store) SaveSkipPrint(ctx context.Context, animeID int, kind string, print []uint32) error {
	blob := make([]byte, len(print)*4)
	for i, v := range print {
		binary.LittleEndian.PutUint32(blob[i*4:], v)
	}
	_, err := s.w.ExecContext(ctx, `
		INSERT INTO skip_print (anime_id, kind, print, found_at) VALUES (?,?,?,?)
		ON CONFLICT(anime_id, kind) DO UPDATE SET print = excluded.print, found_at = excluded.found_at`,
		animeID, kind, blob, time.Now().Unix())
	return err
}

func (s *Store) MarkShared(ctx context.Context, key string) (bool, error) {
	res, err := s.w.ExecContext(ctx, `INSERT INTO skip_shared (key, sent_at) VALUES (?, ?) ON CONFLICT DO NOTHING`,
		key, time.Now().Unix())
	if err != nil {
		return false, err
	}
	n, err := res.RowsAffected()
	return n > 0, err
}

func (s *Store) UnmarkShared(ctx context.Context, key string) {
	s.w.ExecContext(context.WithoutCancel(ctx), `DELETE FROM skip_shared WHERE key = ?`, key)
}
