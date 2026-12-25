-- +goose Up
ALTER TABLE list_entry ADD COLUMN progress_before INTEGER;

-- +goose Down
ALTER TABLE list_entry DROP COLUMN progress_before;
