-- +goose Up
ALTER TABLE torrent_file ADD COLUMN picked INTEGER NOT NULL DEFAULT 0;

UPDATE torrent_file SET picked = 1
WHERE selected = 1 AND anime_id IS NOT NULL AND ep_key IS NOT NULL
  AND info_hash IN (SELECT info_hash FROM torrent WHERE manual = 1)
  AND (SELECT count(*) FROM torrent_file o WHERE o.info_hash = torrent_file.info_hash) = 1;

-- +goose Down
ALTER TABLE torrent_file DROP COLUMN picked;
