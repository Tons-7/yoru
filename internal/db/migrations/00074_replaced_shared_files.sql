-- +goose Up
DROP VIEW episode_file;

CREATE VIEW episode_file AS
SELECT info_hash, file_index, path, size_bytes, anime_id, ep_key, selected, picked, readied_at
FROM torrent_file
UNION ALL
SELECT x.info_hash, x.file_index, f.path, f.size_bytes, x.anime_id, x.ep_key,
       NOT EXISTS (SELECT 1 FROM torrent_file o WHERE o.anime_id = x.anime_id AND o.ep_key = x.ep_key AND o.selected = 1)
       AND NOT EXISTS (
           SELECT 1 FROM file_episode y
           JOIN torrent_file o ON o.info_hash = y.info_hash AND o.file_index = y.file_index AND o.selected = 1
           JOIN torrent n ON n.info_hash = y.info_hash
           WHERE y.anime_id = x.anime_id AND y.ep_key = x.ep_key
             AND (y.info_hash <> x.info_hash OR y.file_index <> x.file_index)
             AND (f.selected = 0
                  OR (n.added_at, y.info_hash, y.file_index) > (t.added_at, x.info_hash, x.file_index))),
       0, f.readied_at
FROM file_episode x
JOIN torrent_file f ON f.info_hash = x.info_hash AND f.file_index = x.file_index
JOIN torrent t ON t.info_hash = x.info_hash;

-- +goose Down
DROP VIEW episode_file;

CREATE VIEW episode_file AS
SELECT info_hash, file_index, path, size_bytes, anime_id, ep_key, selected, picked, readied_at
FROM torrent_file
UNION ALL
SELECT x.info_hash, x.file_index, f.path, f.size_bytes, x.anime_id, x.ep_key,
       NOT EXISTS (SELECT 1 FROM torrent_file o WHERE o.anime_id = x.anime_id AND o.ep_key = x.ep_key AND o.selected = 1),
       0, f.readied_at
FROM file_episode x
JOIN torrent_file f ON f.info_hash = x.info_hash AND f.file_index = x.file_index;
