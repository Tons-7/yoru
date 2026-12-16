-- +goose Up
ALTER TABLE torrent ADD COLUMN title TEXT NOT NULL DEFAULT '';

-- +goose Down
ALTER TABLE torrent DROP COLUMN title;
