-- +goose Up
ALTER TABLE torrent ADD COLUMN readied_at INTEGER;

-- +goose Down
ALTER TABLE torrent DROP COLUMN readied_at;
