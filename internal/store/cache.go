package store

import (
	"context"
	"database/sql"
	"errors"
	"strconv"
	"strings"
	"time"
)

func (s *Store) TrackTorrent(ctx context.Context, infoHash string, engineID int, name string) error {
	tx, err := s.w.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()

	now := time.Now().Unix()
	if _, err := tx.ExecContext(ctx, `
		INSERT INTO torrent (info_hash, engine_id, name, total_bytes, state, added_at)
		VALUES (?,?,?,0,'live',?)
		ON CONFLICT(info_hash) DO UPDATE SET engine_id = excluded.engine_id`,
		infoHash, engineID, name, now); err != nil {
		return err
	}

	if _, err := tx.ExecContext(ctx, `
		INSERT INTO torrent_file (info_hash, file_index, path, size_bytes, selected)
		VALUES (?,?,?,0,1)
		ON CONFLICT(info_hash, file_index) DO NOTHING`,
		infoHash, WholeTorrent, name); err != nil {
		return err
	}

	if _, err := tx.ExecContext(ctx, `
		INSERT INTO cache_entry (info_hash, file_index, bytes_on_disk, pinned, last_played_at, added_at)
		VALUES (?1,?2,0,0,?3,?3)
		ON CONFLICT(info_hash, file_index) DO NOTHING`,
		infoHash, WholeTorrent, now); err != nil {
		return err
	}
	return tx.Commit()
}

const WholeTorrent = -1

func (s *Store) HasTorrent(ctx context.Context, infoHash string) bool {
	var n int
	err := s.r.QueryRowContext(ctx,
		`SELECT count(*) FROM torrent WHERE lower(info_hash) = lower(?)`, infoHash).Scan(&n)
	return err != nil || n > 0
}

func (s *Store) TorrentClaimed(ctx context.Context, infoHash string) bool {
	var n int
	err := s.r.QueryRowContext(ctx, `
		SELECT count(*) FROM torrent_file
		WHERE lower(info_hash) = lower(?) AND (file_index <> ? OR anime_id IS NOT NULL)`,
		infoHash, WholeTorrent).Scan(&n)
	return err != nil || n > 0
}

func (s *Store) TorrentFinishedOrKept(ctx context.Context, infoHash string) bool {
	var n int
	err := s.r.QueryRowContext(ctx, `
		SELECT count(*) FROM cache_entry WHERE lower(info_hash) = lower(?) AND (complete = 1 OR kept = 1)`,
		infoHash).Scan(&n)
	return err != nil || n > 0
}

type TorrentName struct {
	Name, InfoHash string
}

func (s *Store) TorrentNames(ctx context.Context) ([]TorrentName, error) {
	rows, err := s.r.QueryContext(ctx, `
		SELECT name, info_hash FROM torrent WHERE name <> ''
		UNION SELECT path, info_hash FROM torrent_file WHERE path <> ''`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	var out []TorrentName
	for rows.Next() {
		var name, hash string
		if err := rows.Scan(&name, &hash); err != nil {
			return nil, err
		}
		if parts := strings.FieldsFunc(name, func(r rune) bool { return r == '/' || r == '\\' }); len(parts) > 0 {
			out = append(out, TorrentName{parts[0], hash})
		}
	}
	return out, rows.Err()
}

func (s *Store) DropTorrentCache(ctx context.Context, infoHash string) error {
	tx, err := s.w.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()

	held, err := chosenEpisodes(ctx, tx, "", infoHash)
	if err != nil {
		return err
	}

	if _, err := tx.ExecContext(ctx,
		`DELETE FROM cache_entry WHERE lower(info_hash) = lower(?)`, infoHash); err != nil {
		return err
	}
	if _, err := tx.ExecContext(ctx,
		`DELETE FROM torrent WHERE lower(info_hash) = lower(?)`, infoHash); err != nil {
		return err
	}
	if err := chooseOlderCopies(ctx, tx, held); err != nil {
		return err
	}
	return tx.Commit()
}

type CacheEntry struct {
	InfoHash  string `json:"infoHash"`
	FileIndex int    `json:"fileIndex"`
	EngineID  *int   `json:"engineId,omitempty"`
	Bytes     int64  `json:"bytes"`
	Complete  bool   `json:"complete"`
	Pinned    bool   `json:"pinned"`

	Kept       bool   `json:"kept"`
	Protected  bool   `json:"protected"`
	AnimeID    *int   `json:"animeId,omitempty"`
	EpKey      string `json:"epKey,omitempty"`
	Title      string `json:"title,omitempty"`
	LastPlayed int64  `json:"lastPlayed"`

	Also    []string `json:"-"`
	Name    string   `json:"-"`
	Added   int64    `json:"-"`
	Rewatch bool     `json:"-"`
}

func (e CacheEntry) Episodes() []string { return append([]string{e.EpKey}, e.Also...) }

type CacheUsage struct {
	Bytes      int64        `json:"bytes"`
	Budget     int64        `json:"budget"`
	Files      int          `json:"files"`
	Pinned     int          `json:"pinned"`
	Kept       int          `json:"kept"`
	KeptBytes  int64        `json:"keptBytes"`
	Entries    []CacheEntry `json:"entries,omitempty"`
	FreeBytes  *int64       `json:"freeBytes,omitempty"`
	TotalBytes *int64       `json:"totalBytes,omitempty"`
	Drive      string       `json:"drive,omitempty"`
	Away       bool         `json:"away,omitempty"`
}

const cacheListQuery = `
SELECT c.info_hash, c.file_index, t.engine_id, c.bytes_on_disk, c.complete, c.pinned, c.kept,
       CASE WHEN e.status IN ('CURRENT','REPEATING') THEN 1 ELSE 0 END,
       f.anime_id, coalesce(f.ep_key, ''), coalesce(a.title_romaji, t.name),
       c.last_played_at, t.name, c.added_at, c.rewatch
FROM cache_entry c
JOIN torrent t           ON t.info_hash = c.info_hash
LEFT JOIN torrent_file f ON f.info_hash = c.info_hash AND f.file_index = c.file_index
LEFT JOIN anime a        ON a.id = f.anime_id
LEFT JOIN list_entry e   ON e.anime_id = f.anime_id
ORDER BY c.pinned DESC, c.last_played_at DESC`

func (s *Store) CacheEntries(ctx context.Context) ([]CacheEntry, error) {
	also, err := s.alsoInFiles(ctx)
	if err != nil {
		return nil, err
	}
	rows, err := s.r.QueryContext(ctx, cacheListQuery)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	out := []CacheEntry{}
	for rows.Next() {
		var (
			e                                 CacheEntry
			complete, pinned, kept, protected int
		)
		if err := rows.Scan(&e.InfoHash, &e.FileIndex, &e.EngineID, &e.Bytes,
			&complete, &pinned, &kept, &protected, &e.AnimeID, &e.EpKey, &e.Title,
			&e.LastPlayed, &e.Name, &e.Added, &e.Rewatch); err != nil {
			return nil, err
		}
		e.Also = also[FileRef{e.InfoHash, e.FileIndex}]
		e.Complete, e.Pinned, e.Kept, e.Protected = complete == 1, pinned == 1, kept == 1, protected == 1
		out = append(out, e)
	}
	return out, rows.Err()
}

func (s *Store) CacheUsage(ctx context.Context) (CacheUsage, error) {
	entries, err := s.CacheEntries(ctx)
	if err != nil {
		return CacheUsage{}, err
	}

	prefs, err := s.Prefs(ctx, 0)
	if err != nil {
		return CacheUsage{}, err
	}

	usage := CacheUsage{Budget: prefs.Int64("cache.budget_bytes"), Files: len(entries)}
	for _, e := range entries {
		if e.Pinned {
			usage.Pinned++
		}
		if e.Kept {
			usage.Kept++
			usage.KeptBytes += e.Bytes
			continue
		}
		usage.Bytes += e.Bytes
	}
	usage.Entries = entries
	return usage, nil
}

func (s *Store) KeepFile(ctx context.Context, infoHash string, fileIndex int, kept bool) (bool, error) {
	res, err := s.w.ExecContext(ctx,
		`UPDATE cache_entry SET kept = ? WHERE info_hash = ? AND file_index = ?`,
		boolInt(kept), infoHash, fileIndex)
	if err != nil {
		return false, err
	}
	n, _ := res.RowsAffected()
	return n > 0, nil
}

type DownloadFile struct {
	FileIndex int    `json:"fileIndex"`
	EpKey     string `json:"epKey"`
	Kept      bool   `json:"kept"`
	Complete  bool   `json:"complete"`
}

func (s *Store) DownloadFiles(ctx context.Context, infoHash string) ([]DownloadFile, error) {
	rows, err := s.r.QueryContext(ctx, `
		SELECT f.file_index, coalesce(f.ep_key, ''), coalesce(c.kept, 0), coalesce(c.complete, 0)
		FROM torrent_file f
		LEFT JOIN cache_entry c ON c.info_hash = f.info_hash AND c.file_index = f.file_index
		WHERE f.info_hash = ? AND (f.selected = 1 OR `+backAgain+` OR `+heldForAnother+`)
		ORDER BY CAST(f.ep_key AS INTEGER), f.file_index`, infoHash)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	out := []DownloadFile{}
	for rows.Next() {
		var f DownloadFile
		var kept, complete int
		if err := rows.Scan(&f.FileIndex, &f.EpKey, &kept, &complete); err != nil {
			return nil, err
		}
		f.Kept, f.Complete = kept == 1, complete == 1
		out = append(out, f)
	}
	return out, rows.Err()
}

func (s *Store) KeepDownload(ctx context.Context, infoHash string, kept bool) (bool, error) {
	res, err := s.w.ExecContext(ctx,
		`UPDATE cache_entry SET kept = ? WHERE info_hash = ?`, boolInt(kept), infoHash)
	if err != nil {
		return false, err
	}
	n, _ := res.RowsAffected()
	return n > 0, nil
}

func (s *Store) Superseded(ctx context.Context, animeID int, epKey string) ([]string, error) {
	rows, err := s.r.QueryContext(ctx, `
		SELECT DISTINCT f.info_hash FROM torrent_file f
		WHERE f.anime_id = ? AND f.ep_key = ? AND f.selected = 0
		  AND NOT EXISTS (SELECT 1 FROM episode_file s
		                  WHERE s.info_hash = f.info_hash AND s.selected = 1 AND s.file_index <> ?)`,
		animeID, epKey, WholeTorrent)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	var out []string
	for rows.Next() {
		var hash string
		if err := rows.Scan(&hash); err != nil {
			return nil, err
		}
		out = append(out, hash)
	}
	return out, rows.Err()
}

type FileRef struct {
	InfoHash  string
	FileIndex int
}

func (s *Store) SupersededFiles(ctx context.Context, animeID int, epKey string) ([]FileRef, error) {
	rows, err := s.r.QueryContext(ctx, `
		SELECT DISTINCT f.info_hash, f.file_index FROM torrent_file f
		WHERE f.anime_id = ? AND f.ep_key = ? AND f.selected = 0 AND f.file_index >= 0
		  AND NOT `+heldForAnother+`
		  AND EXISTS (SELECT 1 FROM episode_file s
		              WHERE s.info_hash = f.info_hash AND s.selected = 1 AND s.file_index <> ?)`,
		animeID, epKey, WholeTorrent)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []FileRef
	for rows.Next() {
		var f FileRef
		if err := rows.Scan(&f.InfoHash, &f.FileIndex); err != nil {
			return nil, err
		}
		out = append(out, f)
	}
	return out, rows.Err()
}

func (s *Store) SupersededFileReady(ctx context.Context, animeID int, epKey string, f FileRef) (bool, error) {
	var pinned, held, replaced, stranded int
	err := s.r.QueryRowContext(ctx, `
		SELECT
		  EXISTS (SELECT 1 FROM file_episode x
		          WHERE x.info_hash = ? AND x.file_index = ?
		            AND NOT EXISTS (SELECT 1 FROM episode_file n
		                            JOIN cache_entry c ON c.info_hash = n.info_hash AND (c.file_index = n.file_index OR c.file_index = ?)
		                            WHERE n.anime_id = x.anime_id AND n.ep_key = x.ep_key AND n.selected = 1 AND c.complete = 1
		                              AND (n.info_hash <> x.info_hash OR n.file_index <> x.file_index))),
		  EXISTS (SELECT 1 FROM cache_entry WHERE info_hash = ? AND pinned = 1),
		  EXISTS (SELECT 1 FROM cache_entry WHERE info_hash = ? AND file_index = ? AND (complete = 1 OR bytes_on_disk > 0)),
		  EXISTS (SELECT 1 FROM episode_file n
		          JOIN cache_entry c ON c.info_hash = n.info_hash AND (c.file_index = n.file_index OR c.file_index = ?)
		          WHERE n.anime_id = ? AND n.ep_key = ? AND n.selected = 1 AND c.complete = 1
		            AND (n.info_hash <> ? OR (n.file_index <> ? AND NOT EXISTS (
		                SELECT 1 FROM cache_entry k WHERE k.info_hash = ? AND k.file_index = ? AND k.kept = 1))))`,
		f.InfoHash, f.FileIndex, WholeTorrent,
		f.InfoHash, f.InfoHash, f.FileIndex, WholeTorrent, animeID, epKey,
		f.InfoHash, f.FileIndex, f.InfoHash, f.FileIndex).Scan(&stranded, &pinned, &held, &replaced)
	if err != nil {
		return false, err
	}
	return pinned == 0 && (held == 0 || (replaced == 1 && stranded == 0)), nil
}

func (s *Store) SupersededReady(ctx context.Context, animeID int, epKey, infoHash string) (bool, error) {
	var pinned, held, replaced, stranded int
	err := s.r.QueryRowContext(ctx, `
		SELECT
		  EXISTS (SELECT 1 FROM cache_entry WHERE info_hash = ?1 AND pinned = 1),
		  EXISTS (SELECT 1 FROM cache_entry WHERE info_hash = ?1 AND (complete = 1 OR (kept = 1 AND bytes_on_disk > 0))),
		  EXISTS (SELECT 1 FROM episode_file n
		          JOIN cache_entry c ON c.info_hash = n.info_hash AND (c.file_index = n.file_index OR c.file_index = ?2)
		          WHERE n.anime_id = ?3 AND n.ep_key = ?4 AND n.selected = 1 AND n.info_hash <> ?1 AND c.complete = 1),
		  EXISTS (SELECT 1 FROM episode_file o
		          JOIN cache_entry oc ON oc.info_hash = o.info_hash AND oc.file_index = o.file_index AND oc.complete = 1
		          WHERE o.info_hash = ?1 AND o.selected = 0 AND o.file_index >= 0
		            AND o.anime_id IS NOT NULL AND o.ep_key IS NOT NULL
		            AND NOT (o.anime_id = ?3 AND o.ep_key = ?4)
		            AND NOT EXISTS (SELECT 1 FROM episode_file n
		                            JOIN cache_entry c ON c.info_hash = n.info_hash AND (c.file_index = n.file_index OR c.file_index = ?2)
		                            WHERE n.anime_id = o.anime_id AND n.ep_key = o.ep_key AND n.selected = 1
		                              AND n.info_hash <> ?1 AND c.complete = 1))`,
		infoHash, WholeTorrent, animeID, epKey).Scan(&pinned, &held, &replaced, &stranded)
	if err != nil {
		return false, err
	}
	return pinned == 0 && (held == 0 || (replaced == 1 && stranded == 0)), nil
}

type EpisodeRef struct {
	AnimeID int
	EpKey   string
}

func (s *Store) SupersededEpisodes(ctx context.Context) ([]EpisodeRef, error) {
	rows, err := s.r.QueryContext(ctx, `
		SELECT DISTINCT f.anime_id, f.ep_key FROM torrent_file f
		WHERE f.selected = 0 AND f.anime_id IS NOT NULL AND f.ep_key IS NOT NULL`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []EpisodeRef
	for rows.Next() {
		var r EpisodeRef
		if err := rows.Scan(&r.AnimeID, &r.EpKey); err != nil {
			return nil, err
		}
		out = append(out, r)
	}
	return out, rows.Err()
}

func (s *Store) WatchedEpisodes(ctx context.Context, animeID int) (map[int]bool, error) {
	out := map[int]bool{}
	played := map[int]bool{}
	rows, err := s.r.QueryContext(ctx,
		`SELECT ep_key, watched FROM playback WHERE anime_id = ?`, animeID)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	for rows.Next() {
		var key string
		var watched bool
		if err := rows.Scan(&key, &watched); err != nil {
			return nil, err
		}
		if n, err := strconv.Atoi(key); err == nil {
			played[n] = true
			if watched {
				out[n] = true
			}
		}
	}
	if err := rows.Err(); err != nil {
		return nil, err
	}

	var progress int
	var status sql.NullString
	err = s.r.QueryRowContext(ctx,
		`SELECT coalesce(progress, 0), status FROM list_entry WHERE anime_id = ?`, animeID).Scan(&progress, &status)
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return nil, err
	}
	if status.String == "COMPLETED" {
		progress = 0
	}
	for n := 1; n <= progress; n++ {
		if !played[n] {
			out[n] = true
		}
	}
	return out, nil
}

const replayHeld = 7 * 24 * time.Hour

func (s *Store) Viewings(ctx context.Context, animeID int) (finishedAt map[int]int64, partway map[int]bool, err error) {
	threshold := s.thresholdFor(ctx, animeID)
	rows, err := s.r.QueryContext(ctx, `
		SELECT ep_key, position_s, coalesce(duration_s, 0), watched, coalesce(done_s, 0), dismissed, last_played_at, watched_at
		FROM playback WHERE anime_id = ?`, animeID)
	if err != nil {
		return nil, nil, err
	}
	defer rows.Close()
	finishedAt, partway = map[int]int64{}, map[int]bool{}
	recent := time.Now().Add(-replayHeld).Unix()
	for rows.Next() {
		var key string
		var position, duration, done float64
		var watched, dismissed int
		var played, at int64
		if err := rows.Scan(&key, &position, &duration, &watched, &done, &dismissed, &played, &at); err != nil {
			return nil, nil, err
		}
		n, err := strconv.Atoi(key)
		if err != nil {
			continue
		}
		if watched == 1 {
			finishedAt[n] = at
		}
		partway[n] = dismissed == 0 && played >= recent && resumable(position, duration, watched == 1, threshold, done)
	}
	return finishedAt, partway, rows.Err()
}

func (s *Store) StillToWatch(ctx context.Context) (map[string]bool, error) {
	rows, err := s.r.QueryContext(ctx, `
		SELECT c.info_hash, c.complete, f.anime_id, p.ep_key IS NOT NULL,
		       coalesce(p.position_s, 0), coalesce(p.duration_s, 0), coalesce(p.done_s, 0),
		       coalesce(p.watched, 0), coalesce(p.dismissed, 0), coalesce(p.last_played_at, 0),
		       coalesce(e.status, '') = 'COMPLETED' OR CAST(f.ep_key AS INTEGER) BETWEEN 1 AND coalesce(e.progress, 0)
		FROM cache_entry c
		JOIN episode_file f    ON f.info_hash = c.info_hash AND f.file_index = c.file_index
		LEFT JOIN playback p  ON p.anime_id = f.anime_id AND p.ep_key = f.ep_key
		LEFT JOIN list_entry e ON e.anime_id = f.anime_id
		WHERE f.anime_id IS NOT NULL AND coalesce(f.ep_key, '') <> ''
		  AND (f.selected = 1 OR c.complete = 1 AND NOT EXISTS (
		      SELECT 1 FROM torrent_file s JOIN cache_entry n ON n.info_hash = s.info_hash AND n.file_index = s.file_index
		      WHERE s.anime_id = f.anime_id AND s.ep_key = f.ep_key AND s.selected = 1 AND n.complete = 1))`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	type replay struct {
		hash                     string
		animeID                  int
		position, duration, done float64
	}
	out := map[string]bool{}
	var replays []replay
	recent := time.Now().Add(-replayHeld).Unix()
	for rows.Next() {
		var r replay
		var complete, opened, watched, dismissed, seen bool
		var played int64
		if err := rows.Scan(&r.hash, &complete, &r.animeID, &opened, &r.position, &r.duration, &r.done,
			&watched, &dismissed, &played, &seen); err != nil {
			return nil, err
		}
		switch {
		case !opened, !watched && !dismissed && r.position <= 0 && played < recent:
			if complete && !seen {
				out[r.hash] = true
			}
		case dismissed || played < recent:
		case !watched:
			out[r.hash] = true
		default:
			replays = append(replays, r)
		}
	}
	if err := rows.Err(); err != nil {
		return nil, err
	}
	for _, r := range replays {
		if resumable(r.position, r.duration, true, s.thresholdFor(ctx, r.animeID), r.done) {
			out[r.hash] = true
		}
	}
	return out, nil
}

func (s *Store) WatchedAfter(ctx context.Context, animeID int) (map[int]int, error) {
	rows, err := s.r.QueryContext(ctx, `
		SELECT p.ep_key, (SELECT count(*) FROM playback q WHERE q.watched = 1 AND q.last_played_at > p.last_played_at)
		FROM playback p WHERE p.anime_id = ? AND p.watched = 1`, animeID)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := map[int]int{}
	for rows.Next() {
		var key string
		var later int
		if err := rows.Scan(&key, &later); err != nil {
			return nil, err
		}
		if n, err := strconv.Atoi(key); err == nil {
			out[n] = later
		}
	}
	return out, rows.Err()
}

func (s *Store) SetCacheBytes(ctx context.Context, infoHash string, fileIndex int, bytes int64, complete bool) error {
	_, err := s.w.ExecContext(ctx, `
		UPDATE cache_entry SET bytes_on_disk = ?, complete = ?
		WHERE info_hash = ? AND file_index = ?`,
		bytes, boolInt(complete), infoHash, fileIndex)
	return err
}

func (s *Store) PinCache(ctx context.Context, infoHash string, fileIndex int, pinned bool) error {
	_, err := s.w.ExecContext(ctx, `
		UPDATE cache_entry SET pinned = ?, last_played_at = ?
		WHERE info_hash = ? AND file_index = ?`,
		boolInt(pinned), time.Now().Unix(), infoHash, fileIndex)
	return err
}

func (s *Store) UnpinEpisode(ctx context.Context, animeID int, epKey string) error {
	_, err := s.w.ExecContext(ctx, `
		UPDATE cache_entry SET pinned = 0, last_played_at = ?
		WHERE pinned = 1 AND EXISTS (
		    SELECT 1 FROM episode_file f
		    WHERE f.info_hash = cache_entry.info_hash AND (f.file_index = cache_entry.file_index OR cache_entry.file_index = ?)
		      AND f.anime_id = ? AND f.ep_key = ?)`,
		time.Now().Unix(), WholeTorrent, animeID, epKey)
	return err
}

func (s *Store) EpisodeEngines(ctx context.Context, animeID int, epKey string) ([]int, error) {
	rows, err := s.r.QueryContext(ctx, `
		SELECT DISTINCT t.engine_id FROM episode_file f
		JOIN torrent t ON t.info_hash = f.info_hash
		WHERE f.anime_id = ? AND f.ep_key = ? AND coalesce(t.engine_id, 0) > 0`, animeID, epKey)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []int
	for rows.Next() {
		var id int
		if err := rows.Scan(&id); err != nil {
			return nil, err
		}
		out = append(out, id)
	}
	return out, rows.Err()
}

func (s *Store) UnpinAll(ctx context.Context) error {
	_, err := s.w.ExecContext(ctx, `UPDATE cache_entry SET pinned = 0`)
	return err
}

func (s *Store) PinPlaying(ctx context.Context, animeID int, epKey, infoHash string, fileIndex int) error {
	if err := s.PinBeside(ctx, infoHash, fileIndex); err != nil {
		return err
	}
	_, err := s.w.ExecContext(ctx, `
		UPDATE cache_entry SET pinned = 0
		WHERE pinned = 1 AND NOT (info_hash = ? AND file_index = ?) AND EXISTS (
		    SELECT 1 FROM episode_file f
		    WHERE f.info_hash = cache_entry.info_hash AND (f.file_index = cache_entry.file_index OR cache_entry.file_index = ?)
		      AND f.anime_id = ? AND f.ep_key = ?)`,
		infoHash, fileIndex, WholeTorrent, animeID, epKey)
	return err
}

func (s *Store) PinBeside(ctx context.Context, infoHash string, fileIndex int) error {
	tx, err := s.w.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()

	if _, err := tx.ExecContext(ctx, `
		UPDATE cache_entry SET pinned = 1, last_played_at = ?
		WHERE info_hash = ? AND file_index = ?`,
		time.Now().Unix(), infoHash, fileIndex); err != nil {
		return err
	}
	if _, err := tx.ExecContext(ctx,
		`UPDATE torrent SET readied_at = NULL WHERE lower(info_hash) = lower(?) AND readied_at IS NOT NULL`, infoHash); err != nil {
		return err
	}
	if _, err := tx.ExecContext(ctx,
		`UPDATE torrent_file SET readied_at = NULL WHERE info_hash = ? AND file_index = ? AND readied_at IS NOT NULL`, infoHash, fileIndex); err != nil {
		return err
	}
	return tx.Commit()
}

const ReadiedKeep = time.Hour

type ReadiedTorrent struct {
	InfoHash string
	AnimeID  int
	EpKey    string
	At       int64
	Wanted   bool
}

func (s *Store) MarkReadied(ctx context.Context, infoHash string, at int64) error {
	_, err := s.w.ExecContext(ctx,
		`UPDATE torrent SET readied_at = ? WHERE lower(info_hash) = lower(?)`, at, infoHash)
	return err
}

func (s *Store) RenewReadied(ctx context.Context, infoHash string, at int64) error {
	_, err := s.w.ExecContext(ctx,
		`UPDATE torrent SET readied_at = ? WHERE lower(info_hash) = lower(?) AND readied_at IS NOT NULL`, at, infoHash)
	return err
}

func (s *Store) ClearReadied(ctx context.Context, infoHash string) error {
	_, err := s.w.ExecContext(ctx,
		`UPDATE torrent SET readied_at = NULL WHERE lower(info_hash) = lower(?) AND readied_at IS NOT NULL`, infoHash)
	return err
}

func (s *Store) ReadiedTorrents(ctx context.Context) ([]ReadiedTorrent, error) {
	rows, err := s.r.QueryContext(ctx, `
		SELECT t.info_hash, coalesce(max(f.anime_id), 0), coalesce(max(f.ep_key), ''), t.readied_at,
		       EXISTS (SELECT 1 FROM cache_entry c WHERE lower(c.info_hash) = lower(t.info_hash)
		               AND (c.pinned = 1 OR c.kept = 1 OR c.complete = 1))
		       OR EXISTS (SELECT 1 FROM episode_file q JOIN download_queue d ON d.anime_id = q.anime_id AND d.ep_key = q.ep_key
		               WHERE q.info_hash = t.info_hash AND q.selected = 1)
		       OR count(DISTINCT f.ep_key) > 1
		FROM torrent t
		LEFT JOIN torrent_file f ON f.info_hash = t.info_hash AND f.selected = 1 AND f.anime_id IS NOT NULL
		WHERE t.readied_at IS NOT NULL
		GROUP BY t.info_hash`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []ReadiedTorrent
	for rows.Next() {
		var r ReadiedTorrent
		var wanted int
		if err := rows.Scan(&r.InfoHash, &r.AnimeID, &r.EpKey, &r.At, &wanted); err != nil {
			return nil, err
		}
		r.Wanted = wanted == 1
		out = append(out, r)
	}
	return out, rows.Err()
}

func (s *Store) CachedFile(ctx context.Context, animeID int, epKey string) (string, int, error) {
	var hash string
	var index int
	err := s.r.QueryRowContext(ctx, `
		SELECT info_hash, file_index FROM episode_file
		WHERE anime_id = ? AND ep_key = ? AND selected = 1
		LIMIT 1`, animeID, epKey).Scan(&hash, &index)
	if err != nil {
		return "", 0, nil
	}
	return hash, index, nil
}

func (s *Store) FileComplete(ctx context.Context, infoHash string, fileIndex int) bool {
	var complete int
	err := s.r.QueryRowContext(ctx,
		`SELECT complete FROM cache_entry WHERE info_hash = ? AND file_index = ?`,
		infoHash, fileIndex).Scan(&complete)
	return err == nil && complete == 1
}
