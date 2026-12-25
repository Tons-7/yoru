-- +goose Up
CREATE TABLE season_check (
    anime_id INTEGER PRIMARY KEY
) STRICT;

CREATE TABLE saved_report (
    anime_id INTEGER NOT NULL,
    ep_key   TEXT    NOT NULL,
    at       INTEGER NOT NULL,
    PRIMARY KEY (anime_id, ep_key, at)
) STRICT;

-- +goose StatementBegin
CREATE TRIGGER notification_seen AFTER UPDATE OF progress ON list_entry
WHEN new.progress > old.progress BEGIN
    UPDATE notification SET read_at = unixepoch()
    WHERE kind = 'release' AND anime_id = new.anime_id AND episode <= new.progress AND read_at IS NULL;
END;
-- +goose StatementEnd

-- +goose StatementBegin
CREATE TRIGGER notification_seen_entry AFTER INSERT ON list_entry
WHEN new.progress > 0 BEGIN
    UPDATE notification SET read_at = unixepoch()
    WHERE kind = 'release' AND anime_id = new.anime_id AND episode <= new.progress AND read_at IS NULL;
END;
-- +goose StatementEnd

-- +goose Down
DROP TRIGGER IF EXISTS notification_seen_entry;
DROP TRIGGER IF EXISTS notification_seen;
DROP TABLE IF EXISTS saved_report;
DROP TABLE IF EXISTS season_check;
