package store

import (
	"context"
	"database/sql"
	"strconv"
)

func setRewatch(ctx context.Context, tx *sql.Tx, animeID, episode int, on bool) error {
	_, err := tx.ExecContext(ctx, `
		UPDATE cache_entry SET rewatch = ?3 WHERE rewatch <> ?3 AND EXISTS (
		    SELECT 1 FROM episode_file f WHERE f.info_hash = cache_entry.info_hash AND f.file_index = cache_entry.file_index
		      AND f.anime_id = ?1 AND f.ep_key = ?2)
		  AND (?3 = 1 OR NOT EXISTS (
		    SELECT 1 FROM episode_file f WHERE f.info_hash = cache_entry.info_hash AND f.file_index = cache_entry.file_index
		      AND f.selected = 1 AND NOT (f.anime_id = ?1 AND f.ep_key = ?2)
		      AND NOT EXISTS (SELECT 1 FROM playback p WHERE p.anime_id = f.anime_id AND p.ep_key = f.ep_key AND p.watched = 1)))`,
		animeID, strconv.Itoa(episode), boolInt(on))
	return err
}

func endRewatches(ctx context.Context, tx *sql.Tx, animeID int, startedOver bool) error {
	_, err := tx.ExecContext(ctx, `
		UPDATE cache_entry SET rewatch = 0 WHERE rewatch = 1 AND (
		    SELECT min(CAST(f.ep_key AS INTEGER)) FROM episode_file f
		    WHERE f.info_hash = cache_entry.info_hash AND f.file_index = cache_entry.file_index AND f.anime_id = ?1
		  ) > CASE WHEN ?2 THEN 0 ELSE coalesce((SELECT progress FROM list_entry WHERE anime_id = ?1), 0) END`,
		animeID, boolInt(startedOver))
	return err
}
