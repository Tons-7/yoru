-- +goose Up
CREATE TABLE show_time (
    anime_id INTEGER PRIMARY KEY,
    seconds  REAL NOT NULL DEFAULT 0
) STRICT;
INSERT INTO show_time (anime_id, seconds)
SELECT anime_id, sum(played_s) FROM playback WHERE played_s > 0 GROUP BY anime_id;

DELETE FROM follow WHERE anime_id IN (SELECT anime_id FROM list_entry WHERE status IN ('CURRENT', 'REPEATING'));

DELETE FROM airing_delay WHERE EXISTS (
    SELECT 1 FROM anime a WHERE a.id = airing_delay.anime_id AND a.next_episode IS NOT NULL
      AND ((a.next_episode = airing_delay.episode AND a.next_airing_at <= airing_delay.was_at + 86400)
           OR (a.next_episode > airing_delay.episode AND airing_delay.now_at IS NULL)));

-- +goose StatementBegin
CREATE TRIGGER anime_airing_restored AFTER UPDATE OF next_airing_at, next_episode ON anime
WHEN new.next_episode IS NOT NULL AND new.next_airing_at IS NOT NULL
BEGIN
    DELETE FROM airing_delay
    WHERE anime_id = new.id
      AND ((episode = new.next_episode AND new.next_airing_at <= was_at + 86400)
           OR (episode < new.next_episode AND now_at IS NULL));
END;
-- +goose StatementEnd

-- +goose Down
DROP TRIGGER IF EXISTS anime_airing_restored;
DROP TABLE IF EXISTS show_time;
