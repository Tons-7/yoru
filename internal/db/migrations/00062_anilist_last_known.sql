-- +goose Up
INSERT OR IGNORE INTO tracker_push (tracker, anime_id, progress, status, score, pushed_at)
SELECT 'anilist', anime_id, progress, coalesce(status, ''), score, unixepoch()
FROM list_entry
WHERE dirty = 0 AND remote_updated_at > 0 AND anime_id > 0;

-- +goose Down
DELETE FROM tracker_push WHERE tracker = 'anilist';
