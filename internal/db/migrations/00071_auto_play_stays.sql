-- +goose Up
INSERT INTO setting (key, value) VALUES ('playback.autoplay', 'false')
ON CONFLICT(key) DO UPDATE SET value = excluded.value WHERE setting.value = '';

-- +goose Down
SELECT 1;
