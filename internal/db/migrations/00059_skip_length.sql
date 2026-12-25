-- +goose Up
ALTER TABLE skip_own ADD COLUMN length_s REAL;

-- +goose Down
ALTER TABLE skip_own DROP COLUMN length_s;
