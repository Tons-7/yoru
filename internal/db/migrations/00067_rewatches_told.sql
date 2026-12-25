-- +goose Up
ALTER TABLE tracker_push ADD COLUMN repeat_count INTEGER NOT NULL DEFAULT -1;
ALTER TABLE list_entry ADD COLUMN repeat_undone INTEGER NOT NULL DEFAULT 0;

-- +goose Down
ALTER TABLE list_entry DROP COLUMN repeat_undone;
ALTER TABLE tracker_push DROP COLUMN repeat_count;
