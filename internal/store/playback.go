package store

import (
	"context"
	"database/sql"
	"errors"
	"slices"
	"strconv"
	"strings"
	"time"

	"yoru/internal/player"
)

type TorrentRecord struct {
	InfoHash  string
	EngineID  int
	Name      string
	Title     string
	TotalSize int64
	AnimeID   int
	EpKey     string
	FileIndex int
	FilePath  string
	Manual    bool
	Picked    bool
	Aside     bool
	LetGo     bool
}

type PlaybackState struct {
	AnimeID  int
	EpKey    string
	Position float64
	Duration float64
	Played   float64
	Ending   float64
	Catchup  bool
	At       time.Time
	Report   int64
}

const reportsKept = 90 * 24 * time.Hour

const EndingThreshold = "ed"

const endingFloor = 0.7

const playedShare = 0.5

const maxPlayedPerReport = 120.0

func finished(position, duration float64, watched bool, threshold, done float64) bool {
	if done > 0 && position >= done {
		return true
	}
	if duration > 0 {
		return position >= duration*threshold
	}
	return watched
}

func (s *Store) LastPlayed(ctx context.Context) (animeID int, epKey string, ok bool) {
	var watched, dismissed int
	var position, duration, done float64
	err := s.r.QueryRowContext(ctx, `
		SELECT anime_id, ep_key, watched, dismissed, position_s, coalesce(duration_s, 0), coalesce(done_s, 0) FROM playback
		ORDER BY last_played_at DESC, rowid DESC LIMIT 1`).
		Scan(&animeID, &epKey, &watched, &dismissed, &position, &duration, &done)
	if err != nil || dismissed == 1 {
		return 0, "", false
	}
	if watched == 1 && !resumable(position, duration, true, s.thresholdFor(ctx, animeID), done) {
		return 0, "", false
	}
	return animeID, epKey, true
}

func resumable(position, duration float64, watched bool, threshold, done float64) bool {
	return position >= 15 && !finished(position, duration, watched, threshold, done)
}

var ErrRecordOvertaken = errors.New("another release took this episode")

func (s *Store) RecordTorrent(ctx context.Context, t TorrentRecord) error {
	return s.recordTorrent(ctx, t, nil)
}

func (s *Store) RecordTorrentUnlessOvertaken(ctx context.Context, t TorrentRecord, allowed []string) error {
	return s.recordTorrent(ctx, t, append(allowed, t.InfoHash))
}

func (s *Store) recordTorrent(ctx context.Context, t TorrentRecord, allowed []string) error {
	if err := s.EnsureAnime(ctx, t.AnimeID); err != nil {
		return err
	}

	tx, err := s.w.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()

	if allowed != nil {
		var current string
		err := tx.QueryRowContext(ctx, `
			SELECT info_hash FROM torrent_file WHERE anime_id = ? AND ep_key = ? AND selected = 1 LIMIT 1`,
			nullableInt(t.AnimeID), nullable(t.EpKey)).Scan(&current)
		if err != nil && !errors.Is(err, sql.ErrNoRows) {
			return err
		}
		if err == nil && !slices.ContainsFunc(allowed, func(h string) bool { return strings.EqualFold(h, current) }) {
			return ErrRecordOvertaken
		}
	}

	now := time.Now().Unix()
	if _, err := tx.ExecContext(ctx, `
		INSERT INTO torrent (info_hash, engine_id, name, title, total_bytes, state, added_at, manual)
		VALUES (?,?,?,?,?,'live',?,?)
		ON CONFLICT(info_hash) DO UPDATE SET
		    engine_id=excluded.engine_id, state='live', readied_at=NULL,
		    title=CASE WHEN excluded.title <> '' THEN excluded.title ELSE torrent.title END,
		    manual=max(torrent.manual, excluded.manual)`,
		t.InfoHash, t.EngineID, t.Name, t.Title, t.TotalSize, now, boolInt(t.Manual)); err != nil {
		return err
	}

	var sameEpisode bool
	if err := tx.QueryRowContext(ctx, `
		SELECT EXISTS (SELECT 1 FROM torrent_file WHERE info_hash = ? AND file_index = ? AND anime_id IS ? AND ep_key IS ?)`,
		t.InfoHash, t.FileIndex, nullableInt(t.AnimeID), nullable(t.EpKey)).Scan(&sameEpisode); err != nil {
		return err
	}

	if _, err := tx.ExecContext(ctx, `
		INSERT INTO torrent_file (info_hash, file_index, path, size_bytes, anime_id, ep_key, selected, picked)
		VALUES (?,?,?,?,?,?,?,?)
		ON CONFLICT(info_hash, file_index) DO UPDATE SET
		    picked=CASE WHEN torrent_file.anime_id IS excluded.anime_id AND torrent_file.ep_key IS excluded.ep_key
		                THEN max(torrent_file.picked, excluded.picked) ELSE excluded.picked END,
		    anime_id=excluded.anime_id, ep_key=excluded.ep_key, selected=max(torrent_file.selected, excluded.selected), readied_at=NULL`,
		t.InfoHash, t.FileIndex, t.FilePath, t.TotalSize,
		nullableInt(t.AnimeID), nullable(t.EpKey), boolInt(!t.Aside), boolInt(t.Picked)); err != nil {
		return err
	}
	if err := noteBeside(ctx, tx, t.InfoHash, t.FileIndex, t.AnimeID, t.EpKey); err != nil {
		return err
	}

	if !t.Aside {
		if _, err := tx.ExecContext(ctx, `
			UPDATE torrent_file SET selected = 0, readied_at = NULL
			WHERE anime_id = ? AND ep_key = ? AND NOT (info_hash = ? AND file_index = ?)`,
			nullableInt(t.AnimeID), nullable(t.EpKey), t.InfoHash, t.FileIndex); err != nil {
			return err
		}
	}

	var kept int
	if err := tx.QueryRowContext(ctx,
		`DELETE FROM cache_entry WHERE info_hash = ? AND file_index = ? RETURNING kept`,
		t.InfoHash, WholeTorrent).Scan(&kept); err != nil && !errors.Is(err, sql.ErrNoRows) {
		return err
	}

	if _, err := tx.ExecContext(ctx, `
		INSERT INTO cache_entry (info_hash, file_index, bytes_on_disk, pinned, last_played_at, kept, added_at, rewatch)
		VALUES (?1,?2,0,0,?3,?4,?3,
		    EXISTS (SELECT 1 FROM episode_file f JOIN list_entry l ON l.anime_id = f.anime_id
		            WHERE f.info_hash = ?1 AND f.file_index = ?2 AND CAST(f.ep_key AS INTEGER) BETWEEN 1 AND l.progress
		              AND NOT EXISTS (SELECT 1 FROM playback p
		                              WHERE p.anime_id = f.anime_id AND p.ep_key = f.ep_key AND p.watched = 1)))
		ON CONFLICT(info_hash, file_index) DO UPDATE SET
		    last_played_at=excluded.last_played_at, kept=max(cache_entry.kept, excluded.kept),
		    added_at=CASE WHEN ?5 THEN cache_entry.added_at ELSE excluded.added_at END,
		    rewatch=CASE WHEN ?5 THEN cache_entry.rewatch ELSE excluded.rewatch END`,
		t.InfoHash, t.FileIndex, now, kept, sameEpisode); err != nil {
		return err
	}
	if t.Aside {
		return tx.Commit()
	}

	if _, err := tx.ExecContext(ctx, `
		UPDATE cache_entry SET kept = 1
		WHERE info_hash = ? AND file_index = ? AND EXISTS (
		    SELECT 1 FROM cache_entry c
		    JOIN episode_file f ON f.info_hash = c.info_hash AND f.file_index = c.file_index
		    WHERE f.anime_id = ? AND f.ep_key = ? AND c.kept = 1
		      AND NOT (c.info_hash = ? AND c.file_index = ?))`,
		t.InfoHash, t.FileIndex, nullableInt(t.AnimeID), nullable(t.EpKey),
		t.InfoHash, t.FileIndex); err != nil {
		return err
	}
	return tx.Commit()
}

func (s *Store) TorrentForEpisode(ctx context.Context, animeID int, epKey string) (TorrentRecord, bool, error) {
	return s.episodeTorrent(ctx, animeID, epKey, `f.selected = 1`)
}

func (s *Store) TorrentInEngine(ctx context.Context, animeID int, epKey string, engineID, fileIndex int) (TorrentRecord, bool, error) {
	return s.episodeTorrent(ctx, animeID, epKey, `t.engine_id = ? AND f.file_index = ?`, engineID, fileIndex)
}

func (s *Store) episodeTorrent(ctx context.Context, animeID int, epKey, which string, args ...any) (TorrentRecord, bool, error) {
	var t TorrentRecord
	var manual int
	err := s.r.QueryRowContext(ctx, `
		SELECT f.info_hash, coalesce(t.engine_id, 0), coalesce(t.name, ''), t.title,
		       coalesce(f.size_bytes, 0), f.file_index, coalesce(f.path, ''),
		       coalesce(t.manual, 0)
		FROM episode_file f
		JOIN torrent t ON t.info_hash = f.info_hash
		WHERE f.anime_id = ? AND f.ep_key = ? AND `+which+`
		ORDER BY t.engine_id IS NULL, t.added_at DESC
		LIMIT 1`, append([]any{animeID, epKey}, args...)...).
		Scan(&t.InfoHash, &t.EngineID, &t.Name, &t.Title, &t.TotalSize, &t.FileIndex, &t.FilePath, &manual)
	if errors.Is(err, sql.ErrNoRows) {
		return TorrentRecord{}, false, nil
	}
	if err != nil {
		return TorrentRecord{}, false, err
	}
	t.AnimeID, t.EpKey, t.Manual = animeID, epKey, manual == 1
	return t, true, nil
}

func (s *Store) StartedTorrents(ctx context.Context) (map[string]bool, error) {
	rows, err := s.r.QueryContext(ctx, `
		SELECT DISTINCT lower(f.info_hash)
		FROM episode_file f
		JOIN playback p ON p.anime_id = f.anime_id AND p.ep_key = f.ep_key
		WHERE f.selected = 1 AND p.position_s > 0`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	out := map[string]bool{}
	for rows.Next() {
		var hash string
		if err := rows.Scan(&hash); err != nil {
			return nil, err
		}
		out[hash] = true
	}
	return out, rows.Err()
}

func (s *Store) ReconcileTorrents(ctx context.Context, live map[string]int) (matched, orphaned int, err error) {
	if len(live) == 0 {
		return 0, 0, nil
	}
	rows, err := s.r.QueryContext(ctx, `SELECT info_hash, engine_id FROM torrent`)
	if err != nil {
		return 0, 0, err
	}

	type row struct {
		hash string
		id   *int
	}
	var known []row
	for rows.Next() {
		var r row
		if err := rows.Scan(&r.hash, &r.id); err != nil {
			rows.Close()
			return 0, 0, err
		}
		known = append(known, r)
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return 0, 0, err
	}

	byHash := make(map[string]int, len(live))
	for hash, id := range live {
		byHash[strings.ToLower(hash)] = id
	}

	tx, err := s.w.BeginTx(ctx, nil)
	if err != nil {
		return 0, 0, err
	}
	defer tx.Rollback()

	for _, r := range known {
		id, ok := byHash[strings.ToLower(r.hash)]
		if ok {
			if r.id == nil || *r.id != id {
				if _, err := tx.ExecContext(ctx,
					`UPDATE torrent SET engine_id = ?, state = 'live' WHERE info_hash = ?`,
					id, r.hash); err != nil {
					return matched, orphaned, err
				}
			}
			matched++
			continue
		}

		if _, err := tx.ExecContext(ctx,
			`UPDATE torrent SET engine_id = NULL, state = 'gone' WHERE info_hash = ?`,
			r.hash); err != nil {
			return matched, orphaned, err
		}
		orphaned++
	}
	return matched, orphaned, tx.Commit()
}

type Download struct {
	InfoHash   string   `json:"infoHash"`
	Name       string   `json:"name"`
	Title      string   `json:"title,omitempty"`
	Cover      *string  `json:"cover,omitempty"`
	AnimeID    int      `json:"animeId,omitempty"`
	Episode    string   `json:"episode,omitempty"`
	Episodes   []string `json:"episodes"`
	TotalSize  int64    `json:"totalBytes"`
	OnDisk     int64    `json:"bytesOnDisk"`
	Percent    float64  `json:"percent"`
	Pinned     bool     `json:"pinned"`
	Kept       bool     `json:"kept"`
	Readied    int64    `json:"readiedUntil,omitempty"`
	State      string   `json:"state"`
	Paused     bool     `json:"paused"`
	Checking   bool     `json:"checking"`
	Mbps       float64  `json:"mbps,omitempty"`
	Peers      int      `json:"peers,omitempty"`
	Warning    string   `json:"warning,omitempty"`
	FreeBytes  *int64   `json:"freeBytes,omitempty"`
	Drive      string   `json:"drive,omitempty"`
	Group      string   `json:"group,omitempty"`
	Resolution string   `json:"resolution,omitempty"`
	Codec      string   `json:"codec,omitempty"`
	Whole      bool     `json:"-"`
}

func (s *Store) DownloadStatus(ctx context.Context) ([]Download, error) {
	mode := s.TitleMode(ctx, 0)
	beside, err := s.alsoInFiles(ctx)
	if err != nil {
		return nil, err
	}
	also := map[string][]string{}
	for file, keys := range beside {
		also[file.InfoHash] = append(also[file.InfoHash], keys...)
	}

	rows, err := s.r.QueryContext(ctx, `
		SELECT t.info_hash, t.name, coalesce(t.state, ''),
		       max(coalesce(t.total_bytes, 0), coalesce(sum(f.size_bytes), 0)),
		       coalesce(max(f.anime_id), 0),
		       coalesce(group_concat(f.ep_key, ','), ''),
		       coalesce(sum(c.bytes_on_disk), 0), max(coalesce(c.pinned, 0)), max(coalesce(c.kept, 0)),
		       max(a.title_romaji), max(a.title_english), max(a.cover_url), coalesce(t.readied_at, 0),
		       min(EXISTS (SELECT 1 FROM cache_entry w WHERE w.info_hash = f.info_hash AND w.complete = 1
		                   AND (w.file_index = f.file_index OR w.file_index = ?)))
		FROM torrent t
		JOIN (
		    SELECT info_hash, file_index, anime_id, ep_key, size_bytes FROM torrent_file f
		    WHERE f.selected = 1 OR `+backAgain+` OR `+heldForAnother+`
		    ORDER BY info_hash, ep_key IS NULL, CAST(ep_key AS INTEGER), file_index
		) f ON f.info_hash = t.info_hash
		LEFT JOIN cache_entry c ON c.info_hash = f.info_hash AND c.file_index = f.file_index
		LEFT JOIN anime a ON a.id = f.anime_id
		GROUP BY t.info_hash
		ORDER BY t.added_at DESC`, WholeTorrent)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	out := []Download{}
	for rows.Next() {
		var d Download
		var pinned, kept int
		var episodes string
		var romaji, english *string
		var readied int64
		if err := rows.Scan(&d.InfoHash, &d.Name, &d.State, &d.TotalSize,
			&d.AnimeID, &episodes, &d.OnDisk, &pinned, &kept,
			&romaji, &english, &d.Cover, &readied, &d.Whole); err != nil {
			return nil, err
		}
		d.Pinned, d.Kept = pinned == 1, kept == 1
		if readied > 0 && pinned == 0 && kept == 0 {
			d.Readied = time.Unix(readied, 0).Add(ReadiedKeep).UnixMilli()
		}
		d.Episodes = []string{}
		if episodes != "" {
			d.Episodes = strings.Split(episodes, ",")
		}
		if more := also[d.InfoHash]; len(more) > 0 {
			d.Episodes = inOrder(append(d.Episodes, more...))
		}
		d.Episode = strings.Join(d.Episodes, ", ")
		if romaji != nil {
			d.Title = PickTitle(mode, *romaji, english)
		}
		if d.TotalSize > 0 {
			d.Percent = min(100, float64(d.OnDisk)/float64(d.TotalSize)*100)
		}
		out = append(out, d)
	}
	return out, rows.Err()
}

func (s *Store) PlayedAt(ctx context.Context, animeID int, epKey string) (int64, error) {
	var at int64
	err := s.r.QueryRowContext(ctx,
		`SELECT coalesce(last_played_at, 0) FROM playback WHERE anime_id = ? AND ep_key = ?`, animeID, epKey).Scan(&at)
	if errors.Is(err, sql.ErrNoRows) {
		return 0, nil
	}
	return at, err
}

func (s *Store) ResumeAt(ctx context.Context, animeID int, epKey string) (float64, error) {
	var position, duration, done float64
	var watched int
	err := s.r.QueryRowContext(ctx,
		`SELECT position_s, coalesce(duration_s, 0), watched, coalesce(done_s, 0) FROM playback WHERE anime_id = ? AND ep_key = ?`,
		animeID, epKey).Scan(&position, &duration, &watched, &done)
	if errors.Is(err, sql.ErrNoRows) {
		return 0, nil
	}
	if err != nil {
		return 0, err
	}
	if !resumable(position, duration, watched == 1, s.thresholdFor(ctx, animeID), done) {
		return 0, nil
	}
	return position, nil
}

type InProgress struct {
	EpKey    string
	Position float64
	Duration float64
}

func (s *Store) LastInProgress(ctx context.Context, animeID int) (InProgress, bool, error) {
	var p InProgress
	var watched int
	var done float64
	err := s.r.QueryRowContext(ctx, `
		SELECT ep_key, position_s, coalesce(duration_s, 0), watched, coalesce(done_s, 0)
		FROM playback
		WHERE anime_id = ? AND dismissed = 0
		`+latestFirst+`
		LIMIT 1`, animeID).Scan(&p.EpKey, &p.Position, &p.Duration, &watched, &done)
	if errors.Is(err, sql.ErrNoRows) {
		return InProgress{}, false, nil
	}
	if err != nil {
		return InProgress{}, false, err
	}
	if !resumable(p.Position, p.Duration, watched == 1, s.thresholdFor(ctx, animeID), done) {
		return InProgress{}, false, nil
	}
	return p, true, nil
}

func (s *Store) SavePlayback(ctx context.Context, p PlaybackState) (bool, error) {
	watched, _, err := s.SavePlaybackFinished(ctx, p)
	return watched, err
}

func (s *Store) SavePlaybackFinished(ctx context.Context, p PlaybackState) (bool, bool, error) {
	threshold := s.thresholdFor(ctx, p.AnimeID)
	ending := s.endingAt(ctx, p)

	tx, err := s.w.BeginTx(ctx, nil)
	if err != nil {
		return false, false, err
	}
	defer tx.Rollback()

	var (
		position, duration, played float64
		watched                    bool
		existed                    bool
	)
	var flag int
	var last int64
	err = tx.QueryRowContext(ctx,
		`SELECT position_s, coalesce(duration_s, 0), played_s, watched, last_played_at FROM playback WHERE anime_id = ? AND ep_key = ?`,
		p.AnimeID, p.EpKey).Scan(&position, &duration, &played, &flag, &last)
	switch {
	case errors.Is(err, sql.ErrNoRows):
		if err := ensureAnime(ctx, tx, p.AnimeID); err != nil {
			return false, false, err
		}
	case err != nil:
		return false, false, err
	default:
		existed, watched = true, flag == 1
	}

	now := time.Now()
	at := now
	if !p.At.IsZero() && p.At.Before(now) {
		at = p.At
	}
	if p.Report > 0 {
		res, err := tx.ExecContext(ctx,
			`INSERT INTO saved_report (anime_id, ep_key, at) VALUES (?,?,?) ON CONFLICT DO NOTHING`,
			p.AnimeID, p.EpKey, p.Report)
		if err != nil {
			return false, false, err
		}
		if n, _ := res.RowsAffected(); n == 0 {
			return watched, false, nil
		}
		if _, err := tx.ExecContext(ctx, `DELETE FROM saved_report WHERE at < ?`,
			now.Add(-reportsKept).UnixMilli()); err != nil {
			return false, false, err
		}
	}
	older := last > at.Add(time.Minute).Unix()
	kept := position
	reachedBefore := duration > 0 && position/duration >= threshold
	if ending > 0 {
		reachedBefore = position >= ending
	}

	if p.Duration > 0 {
		duration = p.Duration
	}
	limit := maxPlayedPerReport
	if p.Catchup {
		limit = max(duration, limit)
	}
	step := max(0, min(p.Played, limit))
	played += step
	if step > 0 {
		if _, err := tx.ExecContext(ctx, `
			INSERT INTO watch_time (day, seconds) VALUES (?, ?)
			ON CONFLICT(day) DO UPDATE SET seconds = seconds + excluded.seconds`,
			at.Format("2006-01-02"), step); err != nil {
			return false, false, err
		}
		if _, err := tx.ExecContext(ctx, `
			INSERT INTO show_time (anime_id, seconds) VALUES (?, ?)
			ON CONFLICT(anime_id) DO UPDATE SET seconds = seconds + excluded.seconds`,
			p.AnimeID, step); err != nil {
			return false, false, err
		}
	}

	reached := duration > 0 && p.Position/duration >= threshold
	if ending > 0 {
		reached = p.Position >= ending
	}
	var watchedAt int64
	furthest := p.EpKey
	if reached && played >= duration*playedShare {
		watched, watchedAt = true, at.Unix()
		if err := leaveUpNext(ctx, tx, p.AnimeID, p.EpKey); err != nil {
			return false, false, err
		}
		together, err := inVideo(ctx, tx, p.AnimeID, p.EpKey, duration)
		if err != nil {
			return false, false, err
		}
		if len(together) > 0 {
			furthest = together[len(together)-1]
			beside := slices.DeleteFunc(together, func(key string) bool { return key == p.EpKey })
			if err := finishBeside(ctx, tx, p, beside, watchedAt); err != nil {
				return false, false, err
			}
		}
	}

	if !reached || watched || !existed {
		position = p.Position
	}
	if older {
		position = kept
	}

	finished := boolInt(watched && !(existed && flag == 1))
	if watchedAt > 0 && flag == 1 && !reachedBefore {
		behind, err := listBehind(ctx, tx, p.AnimeID, furthest)
		if err != nil {
			return false, false, err
		}
		finished = boolInt(behind)
	}
	resumed := boolInt(step > 0 && !older)
	var done any
	if watched && ending > 0 {
		done = ending
	}

	_, err = tx.ExecContext(ctx, `
		INSERT INTO playback (anime_id, ep_key, position_s, duration_s, played_s, watched, play_count, last_played_at, done_s, watched_at)
		VALUES (?,?,?,?,?,?,?,?,?,?)
		ON CONFLICT(anime_id, ep_key) DO UPDATE SET
		    position_s=excluded.position_s,
		    duration_s=coalesce(nullif(excluded.duration_s, 0), playback.duration_s),
		    played_s=excluded.played_s,
		    watched=max(playback.watched, excluded.watched),
		    dismissed=CASE WHEN ? = 1 THEN 0 ELSE playback.dismissed END,
		    play_count=playback.play_count + ?,
		    last_played_at=excluded.last_played_at,
		    done_s=coalesce(excluded.done_s, playback.done_s),
		    watched_at=max(playback.watched_at, excluded.watched_at)`,
		p.AnimeID, p.EpKey, position, p.Duration, played, boolInt(watched), finished,
		max(last, at.Unix()), done, watchedAt, resumed, finished)
	if err != nil {
		return false, false, err
	}
	return watched, finished == 1, tx.Commit()
}

func listBehind(ctx context.Context, tx *sql.Tx, animeID int, key string) (bool, error) {
	number, err := strconv.Atoi(key)
	if err != nil {
		return false, nil
	}
	at, listed, err := listProgress(ctx, tx, animeID)
	return listed && at.Progress < number, err
}

func (s *Store) Reached(ctx context.Context, p PlaybackState) bool {
	if ending := s.endingAt(ctx, p); ending > 0 {
		return p.Position >= ending
	}
	return p.Duration > 0 && p.Position/p.Duration >= s.thresholdFor(ctx, p.AnimeID)
}

func (s *Store) thresholdFor(ctx context.Context, animeID int) float64 {
	prefs, err := s.Prefs(ctx, animeID)
	if err != nil {
		return defaultThreshold()
	}
	if v := prefs.Float("sync.progress_at"); v > 0 && v <= 1 {
		return v
	}
	return defaultThreshold()
}

func (s *Store) watchedThreshold(ctx context.Context) float64 {
	return s.thresholdFor(ctx, 0)
}

func (s *Store) endingAt(ctx context.Context, p PlaybackState) float64 {
	if p.Duration <= 0 || p.Ending < p.Duration*endingFloor || p.Ending >= p.Duration {
		return 0
	}
	prefs, err := s.Prefs(ctx, p.AnimeID)
	if err != nil || prefs.String("sync.progress_at") != EndingThreshold {
		return 0
	}
	return p.Ending
}

func defaultThreshold() float64 {
	v, err := strconv.ParseFloat(Defaults["sync.progress_at"], 64)
	if err != nil || v <= 0 || v > 1 {
		return 0.9
	}
	return v
}

func (s *Store) SkipRanges(ctx context.Context, animeID, episode int) ([]player.SkipRange, error) {
	rows, err := s.r.QueryContext(ctx, `
		SELECT k.kind, k.start_s, k.end_s, coalesce(k.skip_id, '')
		FROM skip_time k
		JOIN anime a ON a.mal_id = k.mal_id
		WHERE a.id = ? AND k.number = ?
		  AND NOT EXISTS (SELECT 1 FROM skip_shared WHERE key = 'wrong:' || k.skip_id)
		ORDER BY k.start_s`, animeID, episode)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	var out []player.SkipRange
	for rows.Next() {
		r := player.SkipRange{Source: "aniskip"}
		if err := rows.Scan(&r.Kind, &r.Start, &r.End, &r.ID); err != nil {
			return nil, err
		}
		out = append(out, r)
	}
	return out, rows.Err()
}

func nullableInt(v int) any {
	if v == 0 {
		return nil
	}
	return v
}

func (s *Store) PlayableForEpisode(ctx context.Context, animeID int, epKey string) (TorrentRecord, bool, error) {
	return s.playable(ctx, animeID, epKey, false)
}

func (s *Store) FinishedForEpisode(ctx context.Context, animeID int, epKey string) (TorrentRecord, bool, error) {
	return s.playable(ctx, animeID, epKey, true)
}

func (s *Store) playable(ctx context.Context, animeID int, epKey string, finished bool) (TorrentRecord, bool, error) {
	var t TorrentRecord
	var manual, picked int
	err := s.r.QueryRowContext(ctx, `
		SELECT f.info_hash, coalesce(t.engine_id, 0), coalesce(t.name, ''), t.title,
		       coalesce(f.size_bytes, 0), f.file_index, coalesce(f.path, ''),
		       coalesce(t.manual, 0), f.picked, `+backAgain+`
		FROM episode_file f
		JOIN torrent t ON t.info_hash = f.info_hash
		LEFT JOIN cache_entry c ON c.info_hash = f.info_hash AND c.file_index = f.file_index
		WHERE f.anime_id = ? AND f.ep_key = ?
		  AND (f.selected = 1 AND ? = 0 OR (coalesce(c.complete, 0) = 1 AND t.engine_id IS NOT NULL))
		ORDER BY NOT (f.selected = 1 AND f.picked = 1 AND NOT `+stoppedDownload("f")+`), f.picked < 0, coalesce(c.complete, 0) = 0, f.selected = 0,
		         t.engine_id IS NULL, t.added_at DESC
		LIMIT 1`, animeID, epKey, boolInt(finished)).
		Scan(&t.InfoHash, &t.EngineID, &t.Name, &t.Title, &t.TotalSize, &t.FileIndex, &t.FilePath, &manual, &picked, &t.Aside)
	if errors.Is(err, sql.ErrNoRows) {
		return TorrentRecord{}, false, nil
	}
	if err != nil {
		return TorrentRecord{}, false, err
	}
	t.AnimeID, t.EpKey, t.Manual, t.Picked, t.LetGo = animeID, epKey, manual == 1, picked == 1, picked < 0
	return t, true, nil
}

func (s *Store) LetGoOfPick(ctx context.Context, animeID int, epKey string) error {
	tx, err := s.w.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	const letGo = ` lower(info_hash) IN (SELECT lower(info_hash) FROM torrent_file WHERE anime_id = ?1 AND ep_key = ?2 AND picked < 0)`
	for _, change := range []string{
		`UPDATE torrent_file SET picked = -1 WHERE anime_id = ?1 AND ep_key = ?2 AND picked = 1`,
		`UPDATE torrent SET manual = 0 WHERE manual = 1 AND` + letGo + `
			AND NOT EXISTS (SELECT 1 FROM torrent_file o WHERE o.info_hash = torrent.info_hash AND o.picked = 1)`,
		`UPDATE download_queue SET info_hash = NULL, release_name = NULL WHERE anime_id = ?1 AND ep_key = ?2 AND` + letGo,
	} {
		if _, err := tx.ExecContext(ctx, change, animeID, epKey); err != nil {
			return err
		}
	}
	return tx.Commit()
}
