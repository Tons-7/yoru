-- +goose Up
UPDATE filler SET kind = 'unknown'
WHERE source = 'animefillerlist' AND mal_id IN (
    SELECT a.mal_id FROM anime a
    JOIN franchise f ON f.anime_id = a.id
    WHERE f.ordinal > (SELECT min(ordinal) FROM franchise WHERE root_id = f.root_id)
      AND coalesce(a.episode_count, 0) < (
          SELECT max(x.number) FROM filler x WHERE x.mal_id = a.mal_id AND x.source = 'animefillerlist'));

-- +goose Down
SELECT 1;
