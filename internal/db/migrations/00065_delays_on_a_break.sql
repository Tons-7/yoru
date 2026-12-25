-- +goose Up
DROP TRIGGER IF EXISTS anime_airing_delayed;
-- +goose StatementBegin
CREATE TRIGGER anime_airing_delayed AFTER UPDATE OF next_airing_at ON anime
WHEN old.next_episode IS NOT NULL AND old.next_airing_at IS NOT NULL AND (
    (new.next_episode = old.next_episode AND new.next_airing_at > old.next_airing_at + 86400)
    OR (new.next_airing_at IS NULL AND new.status IN ('RELEASING', 'HIATUS', 'NOT_YET_RELEASED')
        AND old.next_airing_at > unixepoch()))
BEGIN
    INSERT INTO airing_delay (anime_id, episode, was_at, now_at, seen_at)
    VALUES (new.id, old.next_episode, old.next_airing_at, new.next_airing_at, unixepoch())
    ON CONFLICT(anime_id, episode) DO UPDATE SET
        now_at = excluded.now_at, seen_at = excluded.seen_at, announced = 0;
END;
-- +goose StatementEnd

-- +goose Down
DROP TRIGGER IF EXISTS anime_airing_delayed;
-- +goose StatementBegin
CREATE TRIGGER anime_airing_delayed AFTER UPDATE OF next_airing_at ON anime
WHEN old.next_episode IS NOT NULL AND old.next_airing_at IS NOT NULL AND (
    (new.next_episode = old.next_episode AND new.next_airing_at > old.next_airing_at + 86400)
    OR (new.next_airing_at IS NULL AND new.status = 'RELEASING' AND old.next_airing_at > unixepoch()))
BEGIN
    INSERT INTO airing_delay (anime_id, episode, was_at, now_at, seen_at)
    VALUES (new.id, old.next_episode, old.next_airing_at, new.next_airing_at, unixepoch())
    ON CONFLICT(anime_id, episode) DO UPDATE SET
        now_at = excluded.now_at, seen_at = excluded.seen_at, announced = 0;
END;
-- +goose StatementEnd
