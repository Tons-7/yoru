package store

import "context"

func (s *Store) AlertsStamp(ctx context.Context) string {
	return s.stamp(ctx, `
		SELECT count(*) || '-' || coalesce(sum(anime_id), 0) || '-' || coalesce(sum(created_at), 0)
		       || '-' || (SELECT count(*) || '-' || coalesce(sum(anime_id), 0)
		                         || '-' || coalesce(sum(CASE value WHEN 'true' THEN anime_id END), 0)
		                  FROM anime_pref WHERE key IN ('notify.enabled', 'autodownload.enabled'))
		FROM follow`)
}

func (s *Store) ReadyStamp(ctx context.Context) string {
	return s.stamp(ctx, `
		SELECT count(*) || '-' || coalesce(sum(anime_id * 10000 + CAST(ep_key AS INTEGER)), 0)
		FROM torrent_file
		WHERE anime_id IS NOT NULL AND selected = 1 AND ep_key <> '' AND ep_key NOT GLOB '*[^0-9]*'`)
}
