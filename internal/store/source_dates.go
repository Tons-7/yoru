package store

import (
	"context"
	"strings"
	"time"
)

const dataKey = "data:"

func (s *Store) NoteData(ctx context.Context, source, mark string, made time.Time) error {
	now := time.Now()
	var at int64
	if !made.IsZero() {
		at = min(made.Unix(), now.Unix())
	}
	_, err := s.w.ExecContext(ctx, `
		INSERT INTO corpus_source (name, refreshed_at, etag) VALUES (?1, ?2, ?3)
		ON CONFLICT(name) DO UPDATE SET
			refreshed_at = CASE WHEN ?2 > 0 THEN ?2 WHEN etag IS NOT ?3 THEN ?4 ELSE refreshed_at END,
			etag = ?3`, dataKey+source, at, mark, now.Unix())
	return err
}

func (s *Store) DataNoted(ctx context.Context, source string) bool {
	at, err := s.SourceRefreshedAt(ctx, dataKey+source)
	return err == nil && !at.IsZero()
}

func (s *Store) SourceDates(ctx context.Context) (map[string]int64, error) {
	rows, err := s.r.QueryContext(ctx,
		`SELECT name, refreshed_at FROM corpus_source WHERE name >= 'data:' AND name < 'data;' AND refreshed_at > 0`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := map[string]int64{}
	for rows.Next() {
		var name string
		var at int64
		if err := rows.Scan(&name, &at); err != nil {
			return nil, err
		}
		out[strings.TrimPrefix(name, dataKey)] = at
	}
	return out, rows.Err()
}
