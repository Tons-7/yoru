-- +goose Up
ALTER TABLE cache_entry ADD COLUMN added_at INTEGER NOT NULL DEFAULT 0;
ALTER TABLE playback ADD COLUMN watched_at INTEGER NOT NULL DEFAULT 0;
UPDATE playback SET watched_at = last_played_at WHERE watched = 1;

-- +goose Down
ALTER TABLE playback DROP COLUMN watched_at;
ALTER TABLE cache_entry DROP COLUMN added_at;
