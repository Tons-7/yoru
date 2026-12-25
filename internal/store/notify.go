package store

import (
	"context"
	"database/sql"
	"encoding/json"
	"strconv"
	"strings"
	"time"
)

type Notification struct {
	ID        int64          `json:"id"`
	Kind      string         `json:"kind"`
	AnimeID   *int           `json:"animeId,omitempty"`
	Episode   *int           `json:"episode,omitempty"`
	Title     string         `json:"title"`
	Body      string         `json:"body,omitempty"`
	Payload   map[string]any `json:"payload,omitempty"`
	CreatedAt int64          `json:"createdAt"`
	Read      bool           `json:"read"`
	Releases  map[int]string `json:"-"`
}

func (s *Store) NewestNotification(ctx context.Context) int64 {
	var id int64
	s.r.QueryRowContext(ctx, `SELECT coalesce(max(id), 0) FROM notification`).Scan(&id)
	return id
}

const (
	NotifyRelease = "release"
	NotifyUpdate  = "update"

	NotifyDelay = "delay"

	NotifySeason = "season"
)

func (s *Store) AddNotification(ctx context.Context, n Notification) (int64, error) {
	payload := "{}"
	if len(n.Payload) > 0 {
		if b, err := json.Marshal(n.Payload); err == nil {
			payload = string(b)
		}
	}

	now := time.Now().Unix()
	if n.CreatedAt <= 0 || n.CreatedAt > now || n.CreatedAt < now-30*24*3600 {
		n.CreatedAt = now
	}
	tx, err := s.w.BeginTx(ctx, nil)
	if err != nil {
		return 0, err
	}
	defer tx.Rollback()
	res, err := tx.ExecContext(ctx, `
		INSERT INTO notification (kind, anime_id, episode, title, body, payload, created_at)
		VALUES (?,?,?,?,?,?,?)`,
		n.Kind, nullableInt(deref(n.AnimeID)), nullableInt(deref(n.Episode)),
		n.Title, nullable(n.Body), payload, n.CreatedAt)
	if err != nil {
		return 0, err
	}
	id, err := res.LastInsertId()
	if err != nil {
		return 0, err
	}
	for episode, infoHash := range n.Releases {
		if err := recordRelease(ctx, tx, infoHash, deref(n.AnimeID), episode, true); err != nil {
			return 0, err
		}
	}
	if err := tx.Commit(); err != nil {
		return 0, err
	}
	if s.onNotify != nil {
		n.ID = id
		go s.onNotify(n)
	}
	return id, nil
}

func (s *Store) Notifications(ctx context.Context, unreadOnly bool, limit int) ([]Notification, error) {
	rows, err := s.r.QueryContext(ctx, `
		SELECT id, kind, anime_id, episode, title, body, payload, created_at, read_at
		FROM notification
		WHERE (? = 0 OR read_at IS NULL)
		ORDER BY created_at DESC, id DESC
		LIMIT ?`, boolInt(unreadOnly), clampLimit(limit, 50, 500))
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	out := []Notification{}
	for rows.Next() {
		var (
			n       Notification
			body    *string
			payload string
			readAt  *int64
		)
		if err := rows.Scan(&n.ID, &n.Kind, &n.AnimeID, &n.Episode, &n.Title,
			&body, &payload, &n.CreatedAt, &readAt); err != nil {
			return nil, err
		}
		if body != nil {
			n.Body = *body
		}
		n.Read = readAt != nil
		json.Unmarshal([]byte(payload), &n.Payload)
		out = append(out, n)
	}
	return out, rows.Err()
}

func (s *Store) UnreadCount(ctx context.Context) (int, error) {
	var n int
	err := s.r.QueryRowContext(ctx,
		`SELECT count(*) FROM notification WHERE read_at IS NULL`).Scan(&n)
	return n, err
}

func (s *Store) MarkRead(ctx context.Context, id int64) error {
	now := time.Now().Unix()
	if id == 0 {
		_, err := s.w.ExecContext(ctx,
			`UPDATE notification SET read_at = ? WHERE read_at IS NULL`, now)
		return err
	}
	_, err := s.w.ExecContext(ctx,
		`UPDATE notification SET read_at = ? WHERE id = ? AND read_at IS NULL`, now, id)
	return err
}

func (s *Store) MarkReadThrough(ctx context.Context, last int64) error {
	_, err := s.w.ExecContext(ctx,
		`UPDATE notification SET read_at = ? WHERE id <= ? AND read_at IS NULL`, time.Now().Unix(), last)
	return err
}

func (s *Store) DeleteNotificationsThrough(ctx context.Context, last int64) (int, error) {
	res, err := s.w.ExecContext(ctx, `DELETE FROM notification WHERE id <= ?`, last)
	if err != nil {
		return 0, err
	}
	n, _ := res.RowsAffected()
	return int(n), nil
}

func (s *Store) DeleteNotification(ctx context.Context, id int64) (int, error) {
	var (
		res interface{ RowsAffected() (int64, error) }
		err error
	)
	if id == 0 {
		res, err = s.w.ExecContext(ctx, `DELETE FROM notification`)
	} else {
		res, err = s.w.ExecContext(ctx, `DELETE FROM notification WHERE id = ?`, id)
	}
	if err != nil {
		return 0, err
	}
	n, _ := res.RowsAffected()
	return int(n), nil
}

func (s *Store) AlreadyNotified(ctx context.Context, infoHash string, animeID, episode int) (bool, error) {
	var one int
	if animeID == 0 || episode <= 0 {
		err := s.r.QueryRowContext(ctx,
			`SELECT 1 FROM notified_release WHERE info_hash = ?`, infoHash).Scan(&one)
		return err == nil, nil
	}
	err := s.r.QueryRowContext(ctx,
		`SELECT 1 FROM notified_release WHERE info_hash = ? AND anime_id = ? AND episode = ?`,
		infoHash, animeID, episode).Scan(&one)
	if err == nil {
		return true, nil
	}

	err = s.r.QueryRowContext(ctx,
		`SELECT 1 FROM notified_release WHERE anime_id = ? AND episode = ? AND announced = 1`,
		animeID, episode).Scan(&one)
	return err == nil, nil
}

func (s *Store) RecordNotified(ctx context.Context, infoHash string, animeID, episode int) error {
	return recordRelease(ctx, s.w, infoHash, animeID, episode, true)
}

func (s *Store) RecordFetched(ctx context.Context, infoHash string, animeID, episode int) error {
	return recordRelease(ctx, s.w, infoHash, animeID, episode, false)
}

func (s *Store) ReleasesStamp(ctx context.Context) string {
	var count, newest int64
	if err := s.r.QueryRowContext(ctx,
		`SELECT count(*), coalesce(max(created_at), 0) FROM notified_release`).Scan(&count, &newest); err != nil {
		return ""
	}
	return strconv.FormatInt(count, 10) + "-" + strconv.FormatInt(newest, 10)
}

func (s *Store) ListStamp(ctx context.Context) string {
	return s.stamp(ctx, `
		SELECT count(*) || '-' || coalesce(sum(local_updated_at), 0) || '-' || coalesce(sum(remote_updated_at), 0)
		       || '-' || coalesce(sum(progress), 0) || '-' || coalesce(sum(score), 0)
		       || '-' || (SELECT count(*) FROM playback WHERE watched = 1)
		       || '-' || (SELECT count(*) || '-' || coalesce(max(updated_at), 0) FROM user_anime)
		FROM list_entry`)
}

func (s *Store) FilesStamp(ctx context.Context) string {
	return s.stamp(ctx, `
		SELECT count(*) || '-' || coalesce(max(id), 0) || '-' || coalesce(sum(missing), 0)
		       || '-' || coalesce(sum(coalesce(anime_id, 0) * 10000 + coalesce(episode, 0)), 0)
		FROM local_file`)
}

func (s *Store) stamp(ctx context.Context, query string) string {
	var stamp string
	if err := s.r.QueryRowContext(ctx, query).Scan(&stamp); err != nil {
		return ""
	}
	return stamp
}

func (s *Store) EpisodeFetched(ctx context.Context, animeID, episode int) bool {
	var one int
	return s.r.QueryRowContext(ctx,
		`SELECT 1 FROM notified_release WHERE anime_id = ? AND episode = ?`, animeID, episode).Scan(&one) == nil
}

type AiringDelay struct {
	AnimeID, Episode int
	WasAt            int64
	NowAt            *int64
}

func (s *Store) UnannouncedDelays(ctx context.Context) ([]AiringDelay, error) {
	rows, err := s.r.QueryContext(ctx, `
		SELECT d.anime_id, d.episode, d.was_at, d.now_at FROM airing_delay d JOIN anime a ON a.id = d.anime_id
		WHERE d.announced = 0 AND (d.now_at IS NULL OR d.now_at > unixepoch())
		  AND coalesce(a.status, '') <> 'FINISHED' AND (a.next_episode IS NULL OR a.next_episode <= d.episode)`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []AiringDelay
	for rows.Next() {
		var d AiringDelay
		if err := rows.Scan(&d.AnimeID, &d.Episode, &d.WasAt, &d.NowAt); err != nil {
			return nil, err
		}
		out = append(out, d)
	}
	return out, rows.Err()
}

func (s *Store) MarkDelayAnnounced(ctx context.Context, animeID, episode int) error {
	_, err := s.w.ExecContext(ctx, `UPDATE airing_delay SET announced = 1 WHERE anime_id = ? AND episode = ?`, animeID, episode)
	return err
}

func (s *Store) CorrectDelayAlerts(ctx context.Context, animeID, episode int, body string, nowAt *int64) error {
	_, err := s.w.ExecContext(ctx, `
		UPDATE notification SET body = ?1, read_at = coalesce(read_at, unixepoch()),
		  payload = CASE WHEN ?2 IS NULL THEN json_remove(payload, '$.nowAt') ELSE json_set(payload, '$.nowAt', ?2) END
		WHERE kind = ?3 AND anime_id = ?4 AND episode = ?5`, body, nowAt, NotifyDelay, animeID, episode)
	return err
}

func (s *Store) ShowDelay(ctx context.Context, animeID int) (d AiringDelay, ok bool) {
	err := s.r.QueryRowContext(ctx, `
		SELECT d.anime_id, d.episode, d.was_at, d.now_at FROM airing_delay d JOIN anime a ON a.id = d.anime_id
		WHERE d.anime_id = ? AND (d.now_at IS NULL OR d.now_at > unixepoch())
		  AND coalesce(a.status, '') <> 'FINISHED' AND (a.next_episode IS NULL OR a.next_episode <= d.episode)
		ORDER BY d.episode DESC LIMIT 1`, animeID).Scan(&d.AnimeID, &d.Episode, &d.WasAt, &d.NowAt)
	return d, err == nil
}

func (s *Store) ShowDelays(ctx context.Context) (map[int]AiringDelay, error) {
	rows, err := s.r.QueryContext(ctx, `
		SELECT d.anime_id, d.episode, d.was_at, d.now_at FROM airing_delay d JOIN anime a ON a.id = d.anime_id
		WHERE (d.now_at IS NULL OR d.now_at > unixepoch())
		  AND coalesce(a.status, '') <> 'FINISHED' AND (a.next_episode IS NULL OR a.next_episode <= d.episode)
		ORDER BY d.anime_id, d.episode`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := map[int]AiringDelay{}
	for rows.Next() {
		var d AiringDelay
		if err := rows.Scan(&d.AnimeID, &d.Episode, &d.WasAt, &d.NowAt); err != nil {
			return nil, err
		}
		out[d.AnimeID] = d
	}
	return out, rows.Err()
}

func (s *Store) Notified(ctx context.Context, kind string, animeID int) bool {
	var one int
	return s.r.QueryRowContext(ctx, `SELECT 1 FROM notification WHERE kind = ? AND anime_id = ? LIMIT 1`,
		kind, animeID).Scan(&one) == nil
}

func (s *Store) HeldEpisode(ctx context.Context, animeID, episode int) bool {
	var one int
	return s.r.QueryRowContext(ctx, `
		SELECT 1 FROM torrent_file f LEFT JOIN torrent t ON t.info_hash = f.info_hash
		WHERE f.anime_id = ? AND f.ep_key = ? AND f.selected = 1 AND t.readied_at IS NULL AND f.readied_at IS NULL
		UNION ALL
		SELECT 1 FROM local_file WHERE anime_id = ? AND episode = ? AND missing = 0
		LIMIT 1`, animeID, strconv.Itoa(episode), animeID, episode).Scan(&one) == nil
}

func (s *Store) TakenAt(ctx context.Context, animeID, episode int) (time.Time, bool) {
	var at sql.NullInt64
	s.r.QueryRowContext(ctx, `SELECT max(created_at) FROM notified_release WHERE anime_id = ? AND episode = ?`,
		animeID, episode).Scan(&at)
	return time.Unix(at.Int64, 0), at.Valid
}

type ReleaseWait struct {
	AnimeID   int       `json:"animeId"`
	Episode   int       `json:"episode"`
	FirstSeen time.Time `json:"-"`
	Title     string    `json:"title"`
	Cover     *string   `json:"cover,omitempty"`
}

func (s *Store) WaitSince(ctx context.Context, animeID, episode int) (time.Time, error) {
	if _, err := s.w.ExecContext(ctx, `INSERT INTO release_wait (anime_id, episode, first_seen) VALUES (?,?,?)
		ON CONFLICT DO NOTHING`, animeID, episode, time.Now().Unix()); err != nil {
		return time.Time{}, err
	}
	var at int64
	err := s.r.QueryRowContext(ctx, `SELECT first_seen FROM release_wait WHERE anime_id = ? AND episode = ?`,
		animeID, episode).Scan(&at)
	return time.Unix(at, 0), err
}

func (s *Store) Waits(ctx context.Context, animeID int) ([]ReleaseWait, error) {
	mode := s.TitleMode(ctx, 0)
	rows, err := s.r.QueryContext(ctx, `
		SELECT w.anime_id, w.episode, w.first_seen, coalesce(a.title_romaji, ''), coalesce(a.title_english, ''),
		       a.cover_url
		FROM release_wait w LEFT JOIN anime a ON a.id = w.anime_id
		WHERE ? = 0 OR w.anime_id = ?
		ORDER BY w.first_seen, w.anime_id, w.episode`, animeID, animeID)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []ReleaseWait
	for rows.Next() {
		var w ReleaseWait
		var at int64
		var romaji, english string
		if err := rows.Scan(&w.AnimeID, &w.Episode, &at, &romaji, &english, &w.Cover); err != nil {
			return nil, err
		}
		w.FirstSeen, w.Title = time.Unix(at, 0), PickTitle(mode, romaji, &english)
		out = append(out, w)
	}
	return out, rows.Err()
}

func (s *Store) EndWait(ctx context.Context, animeID, episode int) error {
	_, err := s.w.ExecContext(ctx, `DELETE FROM release_wait WHERE anime_id = ? AND episode = ?`, animeID, episode)
	return err
}

func (s *Store) FirstRecorded(ctx context.Context, animeID int) int {
	var ep sql.NullInt64
	s.r.QueryRowContext(ctx, `SELECT min(episode) FROM notified_release WHERE anime_id = ? AND episode > 0`, animeID).Scan(&ep)
	return int(ep.Int64)
}

func recordRelease(ctx context.Context, db execer, infoHash string, animeID, episode int, announced bool) error {
	_, err := db.ExecContext(ctx, `
		INSERT INTO notified_release (info_hash, anime_id, episode, created_at, announced)
		VALUES (?,?,?,?,?) ON CONFLICT DO UPDATE SET announced = max(announced, excluded.announced)`,
		infoHash, animeID, max(episode, 0), time.Now().Unix(), boolInt(announced))
	return err
}

type Follow struct {
	AnimeID  int
	Titles   []string
	Episodes int
	Progress int

	NextEpisode  int
	NextAiringAt int64
	EndDate      string
	FollowedAt   int64
}

func (f Follow) Ended(now int64) (time.Duration, bool) {
	ended, err := time.Parse("2006-01-02", f.EndDate)
	if err != nil || f.NextEpisode > 0 || now < ended.Unix() {
		return 0, false
	}
	return time.Duration(now-ended.Unix()) * time.Second, true
}

func (f Follow) Latest(now int64) int {
	switch {
	case f.NextEpisode > 0 && f.NextAiringAt > 0 && f.NextAiringAt <= now:
		return f.NextEpisode
	case f.NextEpisode > 0:
		return f.NextEpisode - 1
	}
	if ended, err := time.Parse("2006-01-02", f.EndDate); err == nil {
		if d := now - ended.Unix(); d >= -9*3600 && d < 7*24*3600 {
			return f.Episodes
		}
	}
	return 0
}

func aired(episode, nextEpisode int, airingAt, now int64) bool {
	if nextEpisode <= 0 || airingAt <= 0 || episode < nextEpisode {
		return true
	}
	if episode > nextEpisode {
		return false
	}
	return airingAt <= now
}

func (s *Store) EpisodeAired(ctx context.Context, animeID, episode int) (bool, int64) {
	var next, at *int
	var status string
	err := s.r.QueryRowContext(ctx,
		`SELECT next_episode, next_airing_at, coalesce(status, '') FROM anime WHERE id = ?`, animeID).Scan(&next, &at, &status)
	if err != nil {
		return true, 0
	}
	if next == nil || at == nil {
		if status == "NOT_YET_RELEASED" {
			return false, 0
		}
		from := s.undatedFrom(ctx, animeID)
		return (from == 0 || episode < from) && !s.onBreak(ctx, animeID, episode), 0
	}
	ok := aired(episode, *next, int64(*at), time.Now().Unix())
	if episode != *next {
		return ok, 0
	}
	return ok, int64(*at)
}

func (s *Store) AiredSince(ctx context.Context, animeID, episode int, since time.Time) bool {
	var next, last int
	var at, airDate int64
	var ended string
	if err := s.r.QueryRowContext(ctx, `
		SELECT coalesce(a.next_episode, 0), coalesce(a.next_airing_at, 0), coalesce(a.end_date, ''), coalesce(a.episode_count, 0),
		       coalesce((SELECT max(air_date) FROM episode WHERE anime_id = a.id AND ep_key = ?), 0)
		FROM anime a WHERE a.id = ?`, strconv.Itoa(episode), animeID).Scan(&next, &at, &ended, &last, &airDate); err != nil {
		return false
	}
	now := time.Now().Unix()
	recent := func(aired int64) bool { return aired >= since.Unix() && aired <= now }
	if next >= episode && at > 0 && recent(at-int64(next-episode)*airingWeek) {
		return true
	}
	if day, err := time.Parse("2006-01-02", ended); err == nil && episode == last && recent(day.Unix()) {
		return true
	}
	return recent(airDate)
}

func (s *Store) DubMissing(ctx context.Context, animeID, after int, since time.Time) ([]int, error) {
	rows, err := s.r.QueryContext(ctx, `
		SELECT episode FROM notified_release WHERE anime_id = ? AND episode > ?
		GROUP BY episode HAVING max(announced) = 0 AND max(created_at) >= ?
		ORDER BY episode DESC`, animeID, after, since.Unix())
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []int
	for rows.Next() {
		var ep int
		if err := rows.Scan(&ep); err != nil {
			return nil, err
		}
		out = append(out, ep)
	}
	return out, rows.Err()
}

func (s *Store) LatestAired(ctx context.Context, animeID int) int {
	var f Follow
	if err := s.r.QueryRowContext(ctx, `
		SELECT coalesce(next_episode, 0), coalesce(next_airing_at, 0), coalesce(end_date, ''), coalesce(episode_count, 0)
		FROM anime WHERE id = ?`, animeID).Scan(&f.NextEpisode, &f.NextAiringAt, &f.EndDate, &f.Episodes); err != nil {
		return 0
	}
	return f.Latest(time.Now().Unix())
}

const followQuery = `
	SELECT anime_id, max(episode_count), max(progress),
	       max(next_episode), max(next_airing_at), max(end_date), max(followed_at)
	FROM (
		SELECT f.anime_id AS anime_id,
		       coalesce(a.episode_count,0) AS episode_count,
		       coalesce(e.progress,0) AS progress,
		       coalesce(a.next_episode,0) AS next_episode,
		       coalesce(a.next_airing_at,0) AS next_airing_at,
		       coalesce(a.end_date,'') AS end_date,
		       f.created_at AS followed_at
		FROM follow f
		LEFT JOIN anime a ON a.id = f.anime_id
		LEFT JOIN list_entry e ON e.anime_id = f.anime_id
		WHERE coalesce(e.status, '') NOT IN ('COMPLETED', 'DROPPED')

		UNION ALL

		SELECT p.anime_id,
		       coalesce(a.episode_count,0), coalesce(e.progress,0),
		       coalesce(a.next_episode,0), coalesce(a.next_airing_at,0), coalesce(a.end_date,''), 0
		FROM anime_pref p
		LEFT JOIN anime a ON a.id = p.anime_id
		LEFT JOIN list_entry e ON e.anime_id = p.anime_id
		WHERE (p.key = 'autodownload.enabled' AND p.value = 'true' AND coalesce(e.status, '') <> 'COMPLETED'
		       OR p.key = 'autodownload.want' AND p.value <> '')
		  AND coalesce(e.status, '') <> 'DROPPED'

		UNION ALL

		SELECT e.anime_id,
		       coalesce(a.episode_count,0), coalesce(e.progress,0),
		       coalesce(a.next_episode,0), coalesce(a.next_airing_at,0), coalesce(a.end_date,''), 0
		FROM list_entry e
		LEFT JOIN anime a ON a.id = e.anime_id
		WHERE e.status IN ('CURRENT', 'REPEATING')
	)
	GROUP BY anime_id`

func (s *Store) Follows(ctx context.Context) ([]Follow, error) {
	rows, err := s.r.QueryContext(ctx, followQuery)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	var out []Follow
	for rows.Next() {
		var f Follow
		if err := rows.Scan(&f.AnimeID, &f.Episodes, &f.Progress, &f.NextEpisode, &f.NextAiringAt, &f.EndDate, &f.FollowedAt); err != nil {
			return nil, err
		}
		out = append(out, f)
	}
	if err := rows.Err(); err != nil {
		return nil, err
	}

	for i := range out {
		out[i].Titles, _ = s.SearchTitles(ctx, out[i].AnimeID)
	}
	return out, nil
}

func (s *Store) SetFollow(ctx context.Context, animeID int, on bool) error {
	if !on {
		return s.Unfollow(ctx, animeID)
	}
	if err := s.EnsureAnime(ctx, animeID); err != nil {
		return err
	}
	_, err := s.w.ExecContext(ctx, `
		INSERT INTO follow (anime_id, created_at) VALUES (?,?)
		ON CONFLICT(anime_id) DO NOTHING`,
		animeID, time.Now().Unix())
	return err
}

type FollowState struct {
	On      bool   `json:"on"`
	Because string `json:"because,omitempty"`
	Wanted  int    `json:"wanted,omitempty"`
	Tracked bool   `json:"tracked,omitempty"`
}

func (s *Store) FollowOf(ctx context.Context, animeID int) (FollowState, error) {
	var followed int
	var status, mute, auto, want string
	err := s.r.QueryRowContext(ctx, `SELECT `+followColumns("?1"), animeID).
		Scan(&followed, &status, &mute, &auto, &want)
	if err != nil {
		return FollowState{}, err
	}
	return followState(followed == 1, status, mute, auto, want), nil
}

func (s *Store) FollowsOf(ctx context.Context, ids []int) (map[int]bool, error) {
	out := make(map[int]bool, len(ids))
	if len(ids) == 0 {
		return out, nil
	}
	list, err := json.Marshal(ids)
	if err != nil {
		return nil, err
	}
	rows, err := s.r.QueryContext(ctx, `SELECT j.value, `+followColumns("j.value")+` FROM json_each(?) j`, string(list))
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	for rows.Next() {
		var id, followed int
		var status, mute, auto, want string
		if err := rows.Scan(&id, &followed, &status, &mute, &auto, &want); err != nil {
			return nil, err
		}
		out[id] = followState(followed == 1, status, mute, auto, want).On
	}
	return out, rows.Err()
}

func followColumns(id string) string {
	return `EXISTS (SELECT 1 FROM follow WHERE anime_id = ` + id + `),
		coalesce((SELECT status FROM list_entry WHERE anime_id = ` + id + `), ''),
		coalesce((SELECT value FROM anime_pref WHERE anime_id = ` + id + ` AND key = 'notify.enabled'), ''),
		coalesce((SELECT value FROM anime_pref WHERE anime_id = ` + id + ` AND key = 'autodownload.enabled'), ''),
		coalesce((SELECT value FROM anime_pref WHERE anime_id = ` + id + ` AND key = 'autodownload.want'), '')`
}

func followState(followed bool, status, mute, auto, want string) FollowState {
	var out FollowState
	if status != "DROPPED" {
		out.Wanted, _ = strconv.Atoi(want)
	}
	listed := status != "COMPLETED" && status != "DROPPED"
	watching := status == "CURRENT" || status == "REPEATING"
	out.Tracked = watching || listed && (followed || auto == "true") || status != "DROPPED" && want != ""
	switch {
	case mute == "false":
	case followed && listed:
		out.On, out.Because = true, "followed"
	case watching:
		out.On, out.Because = true, "watching"
	case auto == "true" && listed:
		out.On, out.Because = true, "auto"
	case out.Wanted > 0:
		out.On, out.Because = true, "followed"
	case followed:
		out.Because = strings.ToLower(status)
	}
	return out
}

func (s *Store) SetNotify(ctx context.Context, animeID int, on bool) error {
	if err := s.SetFollow(ctx, animeID, on); err != nil {
		return err
	}
	mute := ""
	if !on {
		var followed int
		var status, was, auto, want string
		if err := s.r.QueryRowContext(ctx, `SELECT `+followColumns("?1"), animeID).
			Scan(&followed, &status, &was, &auto, &want); err != nil {
			return err
		}
		if status != "" && status != "PLANNING" || followState(false, status, "", auto, want).On {
			mute = "false"
		}
	}
	return s.SetAnimePref(ctx, animeID, "notify.enabled", mute)
}

func (s *Store) Unfollow(ctx context.Context, animeID int) error {
	_, err := s.w.ExecContext(ctx, `DELETE FROM follow WHERE anime_id = ?`, animeID)
	return err
}

func deref[T any](v *T) (out T) {
	if v != nil {
		out = *v
	}
	return out
}

func nullableInt64(v int64) any {
	if v == 0 {
		return nil
	}
	return v
}
