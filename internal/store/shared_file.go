package store

import (
	"cmp"
	"context"
	"database/sql"
	"errors"
	"slices"
	"strconv"

	"yoru/internal/parse"
)

const mostInOneFile = 8

const heldForAnother = `EXISTS (SELECT 1 FROM episode_file x
		WHERE x.info_hash = f.info_hash AND x.file_index = f.file_index AND x.ep_key <> f.ep_key AND x.selected = 1)`

func besideInFile(ctx context.Context, tx *sql.Tx, animeID int, epKey, path string) ([]string, error) {
	rel := parse.Parse(parse.BaseName(path))
	first, last := rel.Episode, rel.EpisodeEnd
	if animeID == 0 || epKey == "" || first <= 0 || last <= first || last-first >= mostInOneFile {
		return nil, nil
	}
	var number, absolute, season, inSeason int
	err := tx.QueryRowContext(ctx, `
		SELECT number, coalesce(absolute, 0), coalesce(season_number, 0), coalesce(tvdb_number, 0)
		FROM episode WHERE anime_id = ? AND ep_key = ? AND is_special = 0`, animeID, epKey).
		Scan(&number, &absolute, &season, &inSeason)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	inside := func(n int) bool { return first <= n && n <= last }
	counted := rel.Season > 0 && season == rel.Season && inSeason > 0
	var which string
	args := []any{animeID, epKey, first, last}
	switch {
	case counted && inside(inSeason):
		which = `tvdb_number BETWEEN ?3 AND ?4 AND season_number = ?5`
		args = append(args, season)
	case counted:
		return nil, nil
	case inside(number):
		which = `number BETWEEN ?3 AND ?4`
	case rel.Season == 0 && inside(absolute):
		which = `absolute BETWEEN ?3 AND ?4`
	default:
		return nil, nil
	}
	rows, err := tx.QueryContext(ctx,
		`SELECT ep_key FROM episode WHERE anime_id = ?1 AND ep_key <> ?2 AND is_special = 0 AND `+which+` ORDER BY number`, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []string
	for rows.Next() {
		var key string
		if err := rows.Scan(&key); err != nil {
			return nil, err
		}
		out = append(out, key)
	}
	return out, rows.Err()
}

func noteBeside(ctx context.Context, tx *sql.Tx, infoHash string, fileIndex, animeID int, epKey string) error {
	var path string
	if err := tx.QueryRowContext(ctx,
		`SELECT path FROM torrent_file WHERE info_hash = ? AND file_index = ?`, infoHash, fileIndex).Scan(&path); err != nil {
		return err
	}
	beside, err := besideInFile(ctx, tx, animeID, epKey, path)
	if err != nil {
		return err
	}
	if _, err := tx.ExecContext(ctx,
		`DELETE FROM file_episode WHERE info_hash = ? AND file_index = ?`, infoHash, fileIndex); err != nil {
		return err
	}
	for _, key := range beside {
		if _, err := tx.ExecContext(ctx,
			`INSERT INTO file_episode (info_hash, file_index, anime_id, ep_key) VALUES (?,?,?,?)`,
			infoHash, fileIndex, animeID, key); err != nil {
			return err
		}
	}
	return nil
}

func (s *Store) NoteSharedFiles(ctx context.Context) (int, error) {
	tx, err := s.w.BeginTx(ctx, nil)
	if err != nil {
		return 0, err
	}
	defer tx.Rollback()
	rows, err := tx.QueryContext(ctx, `
		SELECT info_hash, file_index, anime_id, ep_key FROM torrent_file
		WHERE file_index >= 0 AND anime_id IS NOT NULL AND coalesce(ep_key, '') <> '' AND path <> ''`)
	if err != nil {
		return 0, err
	}
	type file struct {
		hash, epKey    string
		index, animeID int
	}
	var files []file
	for rows.Next() {
		var f file
		if err := rows.Scan(&f.hash, &f.index, &f.animeID, &f.epKey); err != nil {
			rows.Close()
			return 0, err
		}
		files = append(files, f)
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return 0, err
	}
	for _, f := range files {
		if err := noteBeside(ctx, tx, f.hash, f.index, f.animeID, f.epKey); err != nil {
			return 0, err
		}
	}
	var noted int
	if err := tx.QueryRowContext(ctx, `SELECT count(*) FROM file_episode`).Scan(&noted); err != nil {
		return 0, err
	}
	return noted, tx.Commit()
}

func (s *Store) alsoInFiles(ctx context.Context) (map[FileRef][]string, error) {
	rows, err := s.r.QueryContext(ctx, `
		SELECT x.info_hash, x.file_index, x.ep_key FROM episode_file x
		WHERE x.selected = 1 AND EXISTS (SELECT 1 FROM file_episode e
		                                 WHERE e.info_hash = x.info_hash AND e.file_index = x.file_index
		                                   AND e.anime_id = x.anime_id AND e.ep_key = x.ep_key)
		ORDER BY x.info_hash, x.file_index, CAST(x.ep_key AS INTEGER)`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := map[FileRef][]string{}
	for rows.Next() {
		var f FileRef
		var key string
		if err := rows.Scan(&f.InfoHash, &f.FileIndex, &key); err != nil {
			return nil, err
		}
		out[f] = append(out[f], key)
	}
	return out, rows.Err()
}

const severalInLength = 1.5

type querier interface {
	QueryContext(ctx context.Context, query string, args ...any) (*sql.Rows, error)
}

func inVideo(ctx context.Context, q querier, animeID int, epKey string, seconds float64) ([]string, error) {
	rows, err := q.QueryContext(ctx, `
		SELECT DISTINCT o.ep_key FROM episode_file f
		JOIN episode_file o ON o.info_hash = f.info_hash AND o.file_index = f.file_index
		 AND o.anime_id = f.anime_id AND o.selected = 1
		WHERE f.anime_id = ?1 AND f.ep_key = ?2 AND f.selected = 1 AND f.file_index >= 0
		  AND NOT EXISTS (SELECT 1 FROM local_file l
		                  WHERE l.anime_id = ?1 AND l.episode = CAST(?2 AS INTEGER) AND l.missing = 0)
		  AND (?3 <= 0 OR ?3 >= ?4 * 60 * coalesce(
		      (SELECT nullif(runtime, 0) FROM episode WHERE anime_id = ?1 AND ep_key = ?2),
		      (SELECT duration FROM anime WHERE id = ?1), 0))`,
		animeID, epKey, seconds, severalInLength)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var keys []string
	for rows.Next() {
		var key string
		if err := rows.Scan(&key); err != nil {
			return nil, err
		}
		keys = append(keys, key)
	}
	if err := rows.Err(); err != nil || len(keys) < 2 {
		return nil, err
	}
	return inOrder(keys), nil
}

func (s *Store) lastInVideo(ctx context.Context, at Pick) (Pick, error) {
	keys, err := inVideo(ctx, s.r, at.AnimeID, strconv.Itoa(at.Episode), 0)
	if err != nil || len(keys) == 0 {
		return at, err
	}
	if last, err := strconv.Atoi(keys[len(keys)-1]); err == nil {
		at.Episode = max(at.Episode, last)
	}
	return at, nil
}

func (s *Store) SeenInVideo(ctx context.Context, animeID, episode int) ([]int, error) {
	out := []int{episode}
	keys, err := inVideo(ctx, s.r, animeID, strconv.Itoa(episode), 0)
	if err != nil || len(keys) == 0 {
		return out, err
	}
	seen, err := s.playbackByEpisode(ctx, animeID)
	if err != nil {
		return out, err
	}
	for _, key := range keys {
		if n, err := strconv.Atoi(key); err == nil && n != episode && seen[key].watched {
			out = append(out, n)
		}
	}
	slices.Sort(out)
	return out, nil
}

func finishBeside(ctx context.Context, tx *sql.Tx, p PlaybackState, beside []string, at int64) error {
	for _, key := range beside {
		if err := leaveUpNext(ctx, tx, p.AnimeID, key); err != nil {
			return err
		}
		if _, err := tx.ExecContext(ctx, `
			INSERT INTO playback (anime_id, ep_key, position_s, duration_s, watched, play_count, last_played_at, watched_at)
			VALUES (?1,?2,?3,?4,1,1,?5,?5)
			ON CONFLICT(anime_id, ep_key) DO UPDATE SET
			    position_s = excluded.position_s,
			    duration_s = excluded.duration_s,
			    play_count = playback.play_count + (playback.watched = 0),
			    watched = 1,
			    last_played_at = max(playback.last_played_at, excluded.last_played_at),
			    watched_at = max(playback.watched_at, excluded.watched_at)`,
			p.AnimeID, key, p.Position, p.Duration, at); err != nil {
			return err
		}
	}
	return nil
}

func byNumber(a, b string) int {
	x, errX := strconv.Atoi(a)
	y, errY := strconv.Atoi(b)
	if errX != nil || errY != nil {
		return cmp.Or(cmp.Compare(boolInt(errX != nil), boolInt(errY != nil)), cmp.Compare(a, b))
	}
	return cmp.Compare(x, y)
}

func inOrder(keys []string) []string {
	slices.SortStableFunc(keys, byNumber)
	return slices.Compact(keys)
}
