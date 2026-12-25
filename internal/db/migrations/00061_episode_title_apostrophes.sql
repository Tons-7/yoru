-- +goose Up
UPDATE episode SET title_en = replace(title_en, '`', '''') WHERE title_en LIKE '%`%';

-- +goose Down
