package store

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"path/filepath"
	"strings"
	"time"

	"yoru/internal/parse"
)

type LocalFile struct {
	ID         int     `json:"id"`
	Path       string  `json:"path"`
	Size       int64   `json:"size"`
	Modified   int64   `json:"modified"`
	AnimeID    int     `json:"animeId,omitempty"`
	Episode    int     `json:"episode,omitempty"`
	Season     int     `json:"season,omitempty"`
	Title      string  `json:"parsedTitle,omitempty"`
	Resolution string  `json:"resolution,omitempty"`
	Group      string  `json:"releaseGroup,omitempty"`
	Confidence float64 `json:"confidence"`
	Missing    bool    `json:"missing,omitempty"`
	ShowTitle  string  `json:"showTitle,omitempty"`
	Outranked  bool    `json:"outranked,omitempty"`
}

func (s *Store) SaveLocalFiles(ctx context.Context, stamp int64, files []LocalFile) (int, error) {
	if len(files) == 0 {
		return 0, nil
	}

	tx, err := s.w.BeginTx(ctx, nil)
	if err != nil {
		return 0, err
	}
	defer tx.Rollback()

	stmt, err := tx.PrepareContext(ctx, `
		INSERT INTO local_file (path, size, modified, anime_id, episode, season,
		                        parsed_title, resolution, release_group,
		                        confidence, scanned_at, missing)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0)
		ON CONFLICT(path) DO UPDATE SET
		    size = excluded.size,
		    modified = excluded.modified,
		    anime_id = CASE WHEN local_file.confidence >= 1 THEN local_file.anime_id ELSE excluded.anime_id END,
		    episode = CASE WHEN local_file.confidence >= 1 THEN local_file.episode ELSE excluded.episode END,
		    season = CASE WHEN local_file.confidence >= 1 THEN local_file.season ELSE excluded.season END,
		    confidence = CASE WHEN local_file.confidence >= 1 THEN local_file.confidence ELSE excluded.confidence END,
		    parsed_title = excluded.parsed_title,
		    resolution = excluded.resolution,
		    release_group = excluded.release_group,
		    scanned_at = excluded.scanned_at,
		    missing = 0`)
	if err != nil {
		return 0, err
	}
	defer stmt.Close()

	for _, f := range files {
		_, err := stmt.ExecContext(ctx, f.Path, f.Size, f.Modified,
			zeroToNull(f.AnimeID), zeroToNull(f.Episode), zeroToNull(f.Season),
			nullable(f.Title), nullable(f.Resolution), nullable(f.Group),
			f.Confidence, stamp)
		if err != nil {
			return 0, err
		}
	}
	return len(files), tx.Commit()
}

func (s *Store) NextScanStamp(ctx context.Context) (int64, error) {
	var last sql.NullInt64
	if err := s.r.QueryRowContext(ctx,
		`SELECT max(scanned_at) FROM local_file`).Scan(&last); err != nil {
		return 0, err
	}

	stamp := time.Now().UnixNano()
	if last.Valid && stamp <= last.Int64 {
		stamp = last.Int64 + 1
	}
	return stamp, nil
}

func likePrefix(root string) string {
	root = strings.TrimRight(root, `\/`) + string(filepath.Separator)
	r := strings.NewReplacer(`\`, `\\`, `%`, `\%`, `_`, `\_`)
	return r.Replace(root)
}

func (s *Store) HoldsLocal(ctx context.Context, path string) bool {
	var one int
	return s.r.QueryRowContext(ctx, `SELECT 1 FROM local_file WHERE missing = 0 AND (path = ? OR path LIKE ? ESCAPE '\') LIMIT 1`,
		path, likePrefix(path)+"%").Scan(&one) == nil
}

func (s *Store) SweepLocal(ctx context.Context, stamp int64, roots []string, except ...string) (int, error) {
	if len(roots) == 0 {
		return 0, nil
	}
	kept := make([]string, 0, 2*len(except))
	for _, path := range except {
		kept = append(kept, likePrefix(path)+"%", path)
	}
	keep, err := json.Marshal(kept)
	if err != nil {
		return 0, err
	}

	var query strings.Builder
	query.WriteString(`UPDATE local_file SET missing = 1 WHERE scanned_at < ? AND missing = 0 AND (`)
	args := []any{stamp}
	for i, root := range roots {
		if i > 0 {
			query.WriteString(" OR ")
		}
		query.WriteString("path LIKE ? ESCAPE '\\'")
		args = append(args, likePrefix(root)+"%")
	}
	query.WriteString(") AND NOT EXISTS (SELECT 1 FROM json_each(?) k WHERE local_file.path = k.value OR local_file.path LIKE k.value ESCAPE '\\')")
	args = append(args, string(keep))

	res, err := s.w.ExecContext(ctx, query.String(), args...)
	if err != nil {
		return 0, err
	}
	n, _ := res.RowsAffected()
	return int(n), s.carryMatches(ctx)
}

func (s *Store) carryMatches(ctx context.Context) error {
	_, err := s.w.ExecContext(ctx, `
		UPDATE local_file SET anime_id = m.anime_id, episode = m.episode, season = m.season, confidence = m.confidence
		FROM (SELECT size, modified, max(anime_id) AS anime_id, max(episode) AS episode, max(season) AS season,
		             max(confidence) AS confidence
		      FROM local_file
		      WHERE missing = 1 AND confidence >= 1 AND size > 0
		      GROUP BY size, modified
		      HAVING count(DISTINCT coalesce(anime_id, 0) || '-' || coalesce(episode, 0)) = 1) m
		WHERE local_file.missing = 0 AND local_file.confidence < 1
		  AND local_file.size = m.size AND local_file.modified = m.modified`)
	return err
}

func (s *Store) SweepOutside(ctx context.Context, roots []string) (int, error) {
	return s.sweepOutside(ctx, "", nil, roots)
}

func (s *Store) SweepRemoved(ctx context.Context, gone, roots []string) (int, error) {
	if len(gone) == 0 {
		return 0, nil
	}
	args := make([]any, 0, len(gone)+len(roots))
	for _, root := range gone {
		args = append(args, likePrefix(root)+"%")
	}
	under := strings.Repeat(` OR path LIKE ? ESCAPE '\'`, len(gone))
	return s.sweepOutside(ctx, " AND ("+strings.TrimPrefix(under, " OR ")+")", args, roots)
}

func (s *Store) sweepOutside(ctx context.Context, under string, args []any, roots []string) (int, error) {
	var query strings.Builder
	query.WriteString(`UPDATE local_file SET missing = 1 WHERE missing = 0` + under)
	for _, root := range roots {
		query.WriteString(" AND path NOT LIKE ? ESCAPE '\\'")
		args = append(args, likePrefix(root)+"%")
	}
	res, err := s.w.ExecContext(ctx, query.String(), args...)
	if err != nil {
		return 0, err
	}
	n, _ := res.RowsAffected()
	if n == 0 {
		return 0, nil
	}
	return int(n), s.carryMatches(ctx)
}

func (s *Store) MarkLocalMissing(ctx context.Context, id int) error {
	_, err := s.w.ExecContext(ctx, `UPDATE local_file SET missing = 1 WHERE id = ?`, id)
	return err
}

func (s *Store) ForgetMissing(ctx context.Context) (int, error) {
	res, err := s.w.ExecContext(ctx, `DELETE FROM local_file WHERE missing = 1`)
	if err != nil {
		return 0, err
	}
	n, _ := res.RowsAffected()
	return int(n), nil
}

func (s *Store) LocalEpisode(ctx context.Context, animeID, episode int) (LocalFile, error) {
	files, err := s.LocalCopies(ctx, animeID, episode)
	if err != nil || len(files) == 0 {
		return LocalFile{}, err
	}
	return files[0], nil
}

func (s *Store) LocalCopies(ctx context.Context, animeID, episode int) ([]LocalFile, error) {
	rows, err := s.r.QueryContext(ctx, `
		SELECT id, path, size, modified, episode, season,
		       parsed_title, resolution, release_group, confidence
		FROM local_file
		WHERE missing = 0 AND anime_id = ? AND episode = ?
		ORDER BY confidence >= 1 DESC,
		         CASE WHEN coalesce(resolution, '') = '' THEN 480 ELSE CAST(rtrim(resolution, 'pi') AS INTEGER) END DESC,
		         size DESC`,
		animeID, episode)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	var out []LocalFile
	for rows.Next() {
		f := LocalFile{AnimeID: animeID}
		var season, ep sql.NullInt64
		var title, res, group sql.NullString
		if err := rows.Scan(&f.ID, &f.Path, &f.Size, &f.Modified, &ep, &season,
			&title, &res, &group, &f.Confidence); err != nil {
			return nil, err
		}
		f.Episode, f.Season = int(ep.Int64), int(season.Int64)
		f.Title, f.Resolution, f.Group = title.String, res.String, group.String
		out = append(out, f)
	}
	fixedFirst(out)
	return out, rows.Err()
}

func fixedFirst(files []LocalFile) {
	if len(files) < 2 {
		return
	}
	version := make(map[int]int, len(files))
	for _, f := range files {
		name := filepath.Base(f.Path)
		version[f.ID] = parse.Parse(strings.TrimSuffix(name, filepath.Ext(name))).Version
	}
	for i := range files {
		best := i
		for j := i + 1; j < len(files); j++ {
			same := strings.EqualFold(files[i].Group, files[j].Group) && files[i].Resolution == files[j].Resolution &&
				files[i].Confidence >= 1 == (files[j].Confidence >= 1)
			if same && version[files[j].ID] > version[files[best].ID] {
				best = j
			}
		}
		fixed := files[best]
		copy(files[i+1:best+1], files[i:best])
		files[i] = fixed
	}
}

func (s *Store) LocalFile(ctx context.Context, id int) (LocalFile, error) {
	var f LocalFile
	var animeID, season, ep sql.NullInt64
	var title, res, group sql.NullString
	var missing int

	err := s.r.QueryRowContext(ctx, `
		SELECT id, path, size, modified, anime_id, episode, season,
		       parsed_title, resolution, release_group, confidence, missing
		FROM local_file WHERE id = ?`, id).
		Scan(&f.ID, &f.Path, &f.Size, &f.Modified, &animeID, &ep, &season,
			&title, &res, &group, &f.Confidence, &missing)
	if errors.Is(err, sql.ErrNoRows) {
		return LocalFile{}, nil
	}
	if err != nil {
		return LocalFile{}, err
	}

	f.AnimeID, f.Episode, f.Season = int(animeID.Int64), int(ep.Int64), int(season.Int64)
	f.Title, f.Resolution, f.Group = title.String, res.String, group.String
	f.Missing = missing == 1
	return f, nil
}

func (s *Store) LocalFiles(ctx context.Context, animeID int, unmatchedOnly bool, p Paging) (Page[LocalFile], error) {
	return s.LocalFilesView(ctx, animeID, unmatchedOnly, false, p)
}

func (s *Store) LocalFilesView(ctx context.Context, animeID int, unmatchedOnly, missingOnly bool, p Paging) (Page[LocalFile], error) {
	where := `WHERE f.missing = ` + map[bool]string{false: "0", true: "1"}[missingOnly] + ` AND (?1 = 0 OR f.anime_id = ?1)`
	if unmatchedOnly {
		where += ` AND f.anime_id IS NULL`
	}

	var total int
	if err := s.r.QueryRowContext(ctx,
		`SELECT count(*) FROM local_file f `+where, animeID).Scan(&total); err != nil {
		return Page[LocalFile]{}, err
	}

	mode := s.TitleMode(ctx, 0)
	rows, err := s.r.QueryContext(ctx, `
		SELECT f.id, f.path, f.size, f.modified, f.anime_id, f.episode, f.season,
		       f.parsed_title, f.resolution, f.release_group, f.confidence, f.missing,
		       coalesce(a.title_romaji, (SELECT text FROM title WHERE anime_id = f.anime_id
		                                 ORDER BY (kind != 'primary'), id LIMIT 1), ''), a.title_english,
		       f.missing = 0 AND EXISTS (SELECT 1 FROM local_file o
		           WHERE o.missing = 0 AND o.anime_id = f.anime_id AND o.episode = f.episode AND o.id <> f.id)
		FROM local_file f LEFT JOIN anime a ON a.id = f.anime_id `+where+`
		ORDER BY coalesce(f.parsed_title, f.path), f.episode
		LIMIT ?2 OFFSET ?3`, animeID, p.PerPage+1, p.Offset())
	if err != nil {
		return Page[LocalFile]{}, err
	}
	defer rows.Close()

	items := []LocalFile{}
	for rows.Next() {
		var f LocalFile
		var aid, season, ep sql.NullInt64
		var title, res, group sql.NullString
		var missing int
		var romaji string
		var english *string

		if err := rows.Scan(&f.ID, &f.Path, &f.Size, &f.Modified, &aid, &ep, &season,
			&title, &res, &group, &f.Confidence, &missing, &romaji, &english, &f.Outranked); err != nil {
			return Page[LocalFile]{}, err
		}
		f.AnimeID, f.Episode, f.Season = int(aid.Int64), int(ep.Int64), int(season.Int64)
		f.Title, f.Resolution, f.Group = title.String, res.String, group.String
		f.Missing = missing == 1
		if romaji != "" {
			f.ShowTitle = PickTitle(mode, romaji, english)
		}
		items = append(items, f)
	}
	if err := rows.Err(); err != nil {
		return Page[LocalFile]{}, err
	}
	for i, f := range items {
		if f.Outranked {
			first, err := s.LocalEpisode(ctx, f.AnimeID, f.Episode)
			items[i].Outranked = err == nil && first.ID != 0 && first.ID != f.ID
		}
	}
	return NewPage(items, p, total), nil
}

func (s *Store) AssignLocalFile(ctx context.Context, id, animeID, episode int) error {
	_, err := s.w.ExecContext(ctx, `
		UPDATE local_file SET anime_id = ?, episode = ?, confidence = 1
		WHERE id = ?`, zeroToNull(animeID), zeroToNull(episode), id)
	return err
}

func (s *Store) PutBackLocalMatch(ctx context.Context, id, animeID, episode int, confidence float64) error {
	_, err := s.w.ExecContext(ctx, `
		UPDATE local_file SET anime_id = ?, episode = ?, confidence = ?
		WHERE id = ?`, zeroToNull(animeID), zeroToNull(episode), min(max(confidence, 0), 1), id)
	return err
}

func (s *Store) LocalNeighbours(ctx context.Context, f LocalFile) ([]LocalFile, error) {
	folder := filepath.Dir(f.Path)
	rows, err := s.r.QueryContext(ctx, `
		SELECT id, path, coalesce(episode, 0), coalesce(season, 0), coalesce(parsed_title, ''), confidence
		FROM local_file
		WHERE missing = 0 AND anime_id IS ? AND path LIKE ? ESCAPE '\'
		ORDER BY path`, zeroToNull(f.AnimeID), likePrefix(folder)+"%")
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	var out []LocalFile
	for rows.Next() {
		n := LocalFile{AnimeID: f.AnimeID}
		if err := rows.Scan(&n.ID, &n.Path, &n.Episode, &n.Season, &n.Title, &n.Confidence); err != nil {
			return nil, err
		}
		if filepath.Dir(n.Path) == folder {
			out = append(out, n)
		}
	}
	return out, rows.Err()
}

func (s *Store) AssignLocalFiles(ctx context.Context, animeID int, episodes map[int]int) error {
	tx, err := s.w.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	for id, episode := range episodes {
		if _, err := tx.ExecContext(ctx, `
			UPDATE local_file SET anime_id = ?, episode = ?, confidence = 1
			WHERE id = ?`, zeroToNull(animeID), zeroToNull(episode), id); err != nil {
			return err
		}
	}
	return tx.Commit()
}

type LocalStats struct {
	Files     int   `json:"files"`
	Matched   int   `json:"matched"`
	Unmatched int   `json:"unmatched"`
	Missing   int   `json:"missing"`
	Bytes     int64 `json:"bytes"`
	Anime     int   `json:"anime"`
}

func (s *Store) LocalStats(ctx context.Context) (LocalStats, error) {
	var out LocalStats
	err := s.r.QueryRowContext(ctx, `
		SELECT count(*),
		       coalesce(sum(anime_id IS NOT NULL), 0),
		       coalesce(sum(anime_id IS NULL), 0),
		       coalesce(sum(size), 0),
		       count(DISTINCT anime_id)
		FROM local_file WHERE missing = 0`).
		Scan(&out.Files, &out.Matched, &out.Unmatched, &out.Bytes, &out.Anime)
	if err != nil {
		return out, err
	}
	err = s.r.QueryRowContext(ctx,
		`SELECT count(*) FROM local_file WHERE missing = 1`).Scan(&out.Missing)
	return out, err
}
