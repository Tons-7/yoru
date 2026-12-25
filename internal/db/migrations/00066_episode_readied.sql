-- +goose Up
ALTER TABLE torrent_file ADD COLUMN readied_at INTEGER;

-- +goose Down
ALTER TABLE torrent_file DROP COLUMN readied_at;
