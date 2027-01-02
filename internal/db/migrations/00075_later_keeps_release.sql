-- +goose Up
ALTER TABLE download_later ADD COLUMN info_hash TEXT;
ALTER TABLE download_later ADD COLUMN release_name TEXT;

-- +goose Down
ALTER TABLE download_later DROP COLUMN release_name;
ALTER TABLE download_later DROP COLUMN info_hash;
