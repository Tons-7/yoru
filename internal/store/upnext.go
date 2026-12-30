package store

import (
	"cmp"
	"context"
	"database/sql"
	"slices"
	"strconv"
	"time"
)

type UpNextItem struct {
	AnimeID      int     `json:"animeId"`
	Episode      int     `json:"episode"`
	Title        string  `json:"title"`
	Cover        *string `json:"cover,omitempty"`
	EpisodeTitle string  `json:"episodeTitle,omitempty"`
	Minutes      int     `json:"minutes,omitempty"`
	Position     float64 `json:"position,omitempty"`
	Duration     float64 `json:"duration,omitempty"`
	Spoiler      bool    `json:"spoiler,omitempty"`
	Downloaded   bool    `json:"downloaded,omitempty"`
	Film         bool    `json:"film,omitempty"`
	State        string  `json:"state"`
	Art          *Art    `json:"art,omitempty"`
}

type Pick struct {
	AnimeID int `json:"animeId"`
	Episode int `json:"episode"`
}

func (s *Store) UpNext(ctx context.Context) ([]UpNextItem, error) {
	mode := s.TitleMode(ctx, 0)
	rows, err := s.r.QueryContext(ctx, `
		SELECT u.anime_id, u.episode, a.title_romaji, a.title_english, a.cover_url,
		       coalesce(nullif(ep.title_en, ''), ep.title_ja, ''), coalesce(ep.runtime, a.duration, 0),
		       coalesce(pb.position_s, 0), coalesce(pb.duration_s, 0),
		       EXISTS (SELECT 1 FROM episode_file tf
		               JOIN cache_entry c ON c.info_hash = tf.info_hash AND c.file_index = tf.file_index
		               WHERE tf.anime_id = u.anime_id AND tf.ep_key = cast(u.episode AS TEXT) AND c.complete = 1)
		       OR EXISTS (SELECT 1 FROM local_file lf
		                  WHERE lf.anime_id = u.anime_id AND lf.episode = u.episode AND lf.missing = 0),
		       EXISTS (SELECT 1 FROM playback w
		               WHERE w.anime_id = u.anime_id AND w.ep_key = cast(u.episode AS TEXT) AND w.watched = 1),
		       coalesce(a.format, '') = 'MOVIE' AND coalesce(a.episode_count, 1) <= 1,
		       a.key_art, a.banner_url
		FROM up_next u
		JOIN anime a ON a.id = u.anime_id
		LEFT JOIN episode ep ON ep.anime_id = u.anime_id AND ep.ep_key = cast(u.episode AS TEXT)
		LEFT JOIN playback pb ON pb.anime_id = u.anime_id AND pb.ep_key = cast(u.episode AS TEXT) AND pb.watched = 0
		ORDER BY u.show_pos, u.episode`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	out := []UpNextItem{}
	var watched []bool
	for rows.Next() {
		var it UpNextItem
		var seen bool
		var romaji string
		var english, key, banner *string
		if err := rows.Scan(&it.AnimeID, &it.Episode, &romaji, &english, &it.Cover,
			&it.EpisodeTitle, &it.Minutes, &it.Position, &it.Duration, &it.Downloaded, &seen, &it.Film,
			&key, &banner); err != nil {
			return nil, err
		}
		it.Art = ArtFor(it.AnimeID, key, banner, it.Cover)
		watched = append(watched, seen)
		it.Title = PickTitle(mode, romaji, english)
		out = append(out, it)
	}
	if err := rows.Err(); err != nil {
		return nil, err
	}
	refs := make([][2]int, len(out))
	for i, it := range out {
		refs[i] = [2]int{it.AnimeID, it.Episode}
	}
	states, err := s.EpisodeStates(ctx, refs)
	if err != nil {
		return nil, err
	}
	type rule struct {
		mode     string
		next     int
		progress int
	}
	rules := map[int]rule{}
	for i := range out {
		it := &out[i]
		it.State = states[refs[i]]
		r, ok := rules[it.AnimeID]
		if !ok {
			entry, _ := s.ListEntry(ctx, it.AnimeID)
			next, _ := s.NextEpisode(ctx, it.AnimeID, entry.Progress)
			r = rule{s.SpoilerMode(ctx, it.AnimeID), cmp.Or(next, entry.Progress+1), entry.Progress}
			rules[it.AnimeID] = r
		}
		seen := watched[i] || it.Episode <= r.progress || it.Position >= 15
		it.Spoiler = it.EpisodeTitle != "" && HidesSpoilers(r.mode, it.Episode, r.next, seen)
	}
	return out, nil
}

func (s *Store) AddUpNext(ctx context.Context, animeID, episode int) (bool, error) {
	if animeID == 0 || episode <= 0 {
		return false, nil
	}
	if err := s.EnsureAnime(ctx, animeID); err != nil {
		return false, err
	}
	res, err := s.w.ExecContext(ctx, `
		INSERT INTO up_next (anime_id, episode, show_pos, added_at)
		VALUES (?1, ?2, coalesce((SELECT show_pos FROM up_next WHERE anime_id = ?1 LIMIT 1),
		                         (SELECT max(show_pos) FROM up_next) + 1, 1), ?3)
		ON CONFLICT(anime_id, episode) DO NOTHING`, animeID, episode, time.Now().Unix())
	if err != nil {
		return false, err
	}
	n, _ := res.RowsAffected()
	return n > 0, nil
}

func (s *Store) RemoveUpNext(ctx context.Context, animeID, episode int) error {
	query, args := `DELETE FROM up_next WHERE anime_id = ?`, []any{animeID}
	if episode > 0 {
		query += ` AND episode = ?`
		args = append(args, episode)
	}
	_, err := s.w.ExecContext(ctx, query, args...)
	return err
}

func (s *Store) ClearUpNext(ctx context.Context) error {
	_, err := s.w.ExecContext(ctx, `DELETE FROM up_next`)
	return err
}

func (s *Store) MoveUpNext(ctx context.Context, animeID, to int) error {
	tx, err := s.w.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()

	rows, err := tx.QueryContext(ctx, `SELECT anime_id FROM up_next GROUP BY anime_id ORDER BY min(show_pos), anime_id`)
	if err != nil {
		return err
	}
	var shows []int
	for rows.Next() {
		var id int
		if err := rows.Scan(&id); err != nil {
			rows.Close()
			return err
		}
		shows = append(shows, id)
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return err
	}

	at := slices.Index(shows, animeID)
	if at < 0 {
		return nil
	}
	shows = slices.Delete(shows, at, at+1)
	to = min(max(to, 0), len(shows))
	shows = slices.Insert(shows, to, animeID)
	for i, id := range shows {
		if _, err := tx.ExecContext(ctx, `UPDATE up_next SET show_pos = ? WHERE anime_id = ?`, i+1, id); err != nil {
			return err
		}
	}
	return tx.Commit()
}

func (s *Store) FillUpNext(ctx context.Context) (int, error) {
	rows, err := s.r.QueryContext(ctx, `
		SELECT e.anime_id, e.progress FROM list_entry e
		WHERE e.status IN ('CURRENT','REPEATING')
		  AND e.anime_id NOT IN (SELECT anime_id FROM up_next)
		ORDER BY coalesce((SELECT nullif(max(last_played_at), 0) FROM playback p WHERE p.anime_id = e.anime_id),
		                  e.local_updated_at) DESC, e.anime_id`)
	if err != nil {
		return 0, err
	}
	var watching []Pick
	for rows.Next() {
		var p Pick
		if err := rows.Scan(&p.AnimeID, &p.Episode); err != nil {
			rows.Close()
			return 0, err
		}
		watching = append(watching, p)
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return 0, err
	}

	added := 0
	for _, w := range watching {
		next, err := s.NextEpisode(ctx, w.AnimeID, w.Episode)
		if err != nil {
			return added, err
		}
		if next == 0 {
			continue
		}
		ok, err := s.AddUpNext(ctx, w.AnimeID, next)
		if err != nil {
			return added, err
		}
		if ok {
			added++
		}
	}
	return added, nil
}

func (s *Store) UpNextAfter(ctx context.Context, animeID, episode int) ([]UpNextItem, error) {
	items, err := s.UpNext(ctx)
	if err != nil {
		return nil, err
	}
	together, err := inVideo(ctx, s.r, animeID, strconv.Itoa(episode), 0)
	if err != nil {
		return nil, err
	}
	out := items[:0]
	for _, it := range items {
		if it.AnimeID == animeID && (it.Episode == episode || slices.Contains(together, strconv.Itoa(it.Episode))) || s.watched != nil && s.watched(it.AnimeID, it.Episode) {
			continue
		}
		if aired, err := s.onceAired(ctx, it.AnimeID, it.Episode); err != nil {
			return nil, err
		} else if aired == 0 {
			continue
		}
		out = append(out, it)
	}
	return out, nil
}

func (s *Store) PlayOrder(ctx context.Context, animeID, episode, n int) (picks []Pick, fromList int, err error) {
	items, err := s.UpNextAfter(ctx, animeID, episode)
	if err != nil {
		return nil, 0, err
	}
	for _, it := range items[:min(n, len(items))] {
		picks = append(picks, Pick{AnimeID: it.AnimeID, Episode: it.Episode})
	}
	fromList = len(picks)
	last := Pick{AnimeID: animeID, Episode: episode}
	for len(picks) < n {
		if len(picks) > 0 {
			last = picks[len(picks)-1]
		}
		if last, err = s.lastInVideo(ctx, last); err != nil {
			return nil, 0, err
		}
		next, err := s.NextEpisode(ctx, last.AnimeID, last.Episode)
		if err != nil {
			return nil, 0, err
		}
		if next == 0 {
			sequel, ok := s.SequelPick(ctx, last.AnimeID)
			if !ok || !s.isFinale(ctx, last) {
				break
			}
			picks = append(picks, sequel)
			continue
		}
		picks = append(picks, Pick{AnimeID: last.AnimeID, Episode: next})
	}
	return picks, fromList, nil
}

func (s *Store) isFinale(ctx context.Context, p Pick) bool {
	total := s.LastEpisode(ctx, p.AnimeID)
	return total > 0 && (p.Episode >= total || s.onlyFillerAfter(ctx, p, total))
}

func (s *Store) SkipsEpisode(ctx context.Context, animeID, episode int) bool {
	prefs, err := s.Prefs(ctx, animeID)
	if err != nil || !prefs.Bool("playback.skip_filler") {
		return false
	}
	var one int
	return s.r.QueryRowContext(ctx, `
		SELECT 1 FROM anime a
		JOIN filler f ON f.mal_id = a.mal_id AND f.number = ?
		WHERE a.id = ? AND (f.kind = 'filler' OR f.recap = 1)`, episode, animeID).Scan(&one) == nil
}

func (s *Store) onlyFillerAfter(ctx context.Context, p Pick, total int) bool {
	prefs, err := s.Prefs(ctx, p.AnimeID)
	if err != nil || !prefs.Bool("playback.skip_filler") {
		return false
	}
	var skipped int
	err = s.r.QueryRowContext(ctx, `
		SELECT count(DISTINCT e.number) FROM episode e
		JOIN anime a  ON a.id = e.anime_id AND a.next_episode IS NULL AND coalesce(a.status, '') <> 'NOT_YET_RELEASED'
		JOIN filler f ON f.mal_id = a.mal_id AND f.number = e.number
		WHERE e.anime_id = ?1 AND e.is_special = 0 AND e.number > ?2 AND e.number <= ?3
		  AND (e.air_date IS NULL OR e.air_date <= unixepoch())
		  AND (f.kind = 'filler' OR f.recap = 1)`,
		p.AnimeID, p.Episode, total).Scan(&skipped)
	return err == nil && skipped == total-p.Episode
}

func leaveUpNext(ctx context.Context, tx *sql.Tx, animeID int, epKey string) error {
	episode, err := strconv.Atoi(epKey)
	if err != nil {
		return nil
	}
	_, err = tx.ExecContext(ctx, `DELETE FROM up_next WHERE anime_id = ? AND episode = ?`, animeID, episode)
	return err
}
