package store

import "context"

func (s *Store) SnapshotTo(ctx context.Context, path string) error {
	return s.snapshot(ctx, path)
}

func (s *Store) SnapshotSize(ctx context.Context) (int64, error) {
	var size int64
	err := s.r.QueryRowContext(ctx, `
		SELECT (page_count - freelist_count) * page_size
		FROM pragma_page_count(), pragma_freelist_count(), pragma_page_size()`).Scan(&size)
	return size, err
}

func (s *Store) FinalSnapshotTo(ctx context.Context, path string) error {
	_, err := s.w.ExecContext(ctx, `VACUUM INTO ?`, path)
	return err
}
