-- +goose Up
ALTER TABLE anime ADD COLUMN key_art TEXT;
ALTER TABLE list_entry ADD COLUMN added_at INTEGER NOT NULL DEFAULT 0;

-- +goose Down
ALTER TABLE list_entry DROP COLUMN added_at;
ALTER TABLE anime DROP COLUMN key_art;
