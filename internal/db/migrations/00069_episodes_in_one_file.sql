-- +goose Up
CREATE TABLE file_episode (
    info_hash  TEXT    NOT NULL,
    file_index INTEGER NOT NULL,
    anime_id   INTEGER NOT NULL REFERENCES anime(id) ON DELETE CASCADE,
    ep_key     TEXT    NOT NULL,
    PRIMARY KEY (info_hash, file_index, anime_id, ep_key),
    FOREIGN KEY (info_hash, file_index)
        REFERENCES torrent_file(info_hash, file_index) ON DELETE CASCADE
) STRICT;

CREATE INDEX file_episode_of ON file_episode(anime_id, ep_key);

CREATE VIEW episode_file AS
SELECT info_hash, file_index, path, size_bytes, anime_id, ep_key, selected, picked, readied_at
FROM torrent_file
UNION ALL
SELECT x.info_hash, x.file_index, f.path, f.size_bytes, x.anime_id, x.ep_key,
       NOT EXISTS (SELECT 1 FROM torrent_file o WHERE o.anime_id = x.anime_id AND o.ep_key = x.ep_key AND o.selected = 1),
       0, f.readied_at
FROM file_episode x
JOIN torrent_file f ON f.info_hash = x.info_hash AND f.file_index = x.file_index;

-- +goose Down
DROP VIEW episode_file;
DROP TABLE file_episode;
