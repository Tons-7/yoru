package store

import (
	"context"
	"maps"
	"slices"
	"strings"
)

func (s *Store) DownloadsStamp(ctx context.Context) string {
	return s.stamp(ctx, `
		SELECT (SELECT count(*) || '-' || coalesce(sum(selected * (file_index + 2)), 0) || '-' || count(readied_at)
		        FROM torrent_file)
		       || '/' || (SELECT count(*) || '-' || coalesce(sum(complete), 0) || '-' || coalesce(sum(pinned), 0)
		                         || '-' || coalesce(sum(kept), 0) FROM cache_entry)
		       || '/' || (SELECT count(*) || '-' || coalesce(sum(anime_id * 1000 + episode), 0)
		                         || '-' || coalesce(sum(attempts), 0)
		                         || '-' || coalesce(sum(CASE state WHEN 'pending' THEN 1 WHEN 'active' THEN 1000
		                                                WHEN 'paused' THEN 1000000 ELSE 1000000000 END), 0)
		                         || '-' || coalesce(sum((queued_at % 1000003) * (anime_id * 1000 + episode)), 0)
		                  FROM download_queue)
		       || '/' || (SELECT count(*) || '-' || coalesce(sum(anime_id * 1000 + episode), 0) FROM release_wait)
		       || '/' || (SELECT count(*) || '-' || coalesce(sum(anime_id * 1000 + episode), 0)
		                         || '-' || coalesce(sum(start_at), 0) FROM download_later)`)
}

func (s *Store) DetailsStamp(ctx context.Context) string {
	return s.stamp(ctx, `
		SELECT count(a.status) || '-' || count(a.cover_url) || '-' || coalesce(sum(unicode(a.status) * a.id), 0)
		       || '-' || coalesce(sum(a.episode_count), 0) || '-' || coalesce(sum(a.next_episode), 0)
		       || '-' || coalesce(sum(length(a.title_romaji)), 0)
		FROM anime a
		WHERE a.id IN (SELECT anime_id FROM list_entry UNION SELECT anime_id FROM user_anime)`)
}

func (s *Store) UpNextStamp(ctx context.Context) string {
	return s.stamp(ctx, `
		SELECT (SELECT count(*) || '-' || coalesce(sum(show_pos * (anime_id * 1000 + episode)), 0) FROM up_next)
		       || '/' || (SELECT count(*) || '-' || coalesce(sum(dismissed), 0) || '-' || coalesce(sum(watched), 0)
		              FROM playback)`)
}

func (s *Store) PrefsStamp(ctx context.Context) string {
	prefs, err := s.Prefs(ctx, 0)
	if err != nil {
		return ""
	}
	var out strings.Builder
	all := prefs.All()
	for _, key := range slices.Sorted(maps.Keys(all)) {
		out.WriteString(key + "=" + all[key] + "\n")
	}
	out.WriteString(s.stamp(ctx, `
		SELECT coalesce(group_concat(anime_id || key || '=' || value, char(10)), '')
		FROM (SELECT anime_id, key, value FROM anime_pref ORDER BY anime_id, key)`))
	return ArtVersion(out.String())
}

func (s *Store) DevicesStamp(ctx context.Context) string {
	return s.stamp(ctx, `
		SELECT coalesce(group_concat(id || status, ','), '') FROM (SELECT id, status FROM access_device ORDER BY id)`)
}
