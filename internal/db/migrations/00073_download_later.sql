-- +goose Up
CREATE TABLE download_later (
    anime_id INTEGER NOT NULL REFERENCES anime(id) ON DELETE CASCADE,
    episode  INTEGER NOT NULL,
    season   INTEGER NOT NULL DEFAULT 0,
    start_at INTEGER NOT NULL,
    PRIMARY KEY (anime_id, episode)
) STRICT;

CREATE INDEX download_later_start ON download_later (start_at);

-- +goose Down
DROP TABLE download_later;
