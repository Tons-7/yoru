-- +goose Up
ALTER TABLE cache_entry ADD COLUMN rewatch INTEGER NOT NULL DEFAULT 0;
UPDATE cache_entry SET rewatch = 1
WHERE EXISTS (
    SELECT 1 FROM torrent_file f
    JOIN list_entry e ON e.anime_id = f.anime_id
    WHERE f.info_hash = cache_entry.info_hash AND f.file_index = cache_entry.file_index
      AND CAST(f.ep_key AS INTEGER) BETWEEN 1 AND e.progress
      AND cache_entry.added_at > e.local_updated_at
      AND NOT EXISTS (SELECT 1 FROM playback p WHERE p.anime_id = f.anime_id AND p.ep_key = f.ep_key AND p.watched = 1));

-- +goose Down
ALTER TABLE cache_entry DROP COLUMN rewatch;
