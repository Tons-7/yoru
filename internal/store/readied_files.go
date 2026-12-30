package store

import "context"

type ReadiedFile struct {
	ReadiedTorrent
	FileIndex int
}

func (s *Store) MarkFileReadied(ctx context.Context, infoHash string, fileIndex int, at int64) error {
	_, err := s.w.ExecContext(ctx,
		`UPDATE torrent_file SET readied_at = ? WHERE lower(info_hash) = lower(?) AND file_index = ?`, at, infoHash, fileIndex)
	return err
}

func (s *Store) RenewFileReadied(ctx context.Context, infoHash string, fileIndex int, at int64) error {
	_, err := s.w.ExecContext(ctx, `
		UPDATE torrent_file SET readied_at = ?
		WHERE lower(info_hash) = lower(?) AND file_index = ? AND readied_at IS NOT NULL`, at, infoHash, fileIndex)
	return err
}

func (s *Store) ClearFileReadied(ctx context.Context, infoHash string, fileIndex int) error {
	_, err := s.w.ExecContext(ctx, `
		UPDATE torrent_file SET readied_at = NULL
		WHERE lower(info_hash) = lower(?1) AND (file_index = ?2 OR ?2 < 0) AND readied_at IS NOT NULL`, infoHash, fileIndex)
	return err
}

func (s *Store) ReadiedAt(ctx context.Context, infoHash string, fileIndex int) int64 {
	var at int64
	_ = s.r.QueryRowContext(ctx, `
		SELECT max(coalesce(t.readied_at, 0), coalesce(f.readied_at, 0))
		FROM torrent_file f JOIN torrent t ON t.info_hash = f.info_hash
		WHERE lower(f.info_hash) = lower(?) AND f.file_index = ?`, infoHash, fileIndex).Scan(&at)
	return at
}

func (s *Store) ReadiedFiles(ctx context.Context) ([]ReadiedFile, error) {
	rows, err := s.r.QueryContext(ctx, `
		SELECT f.info_hash, f.file_index, coalesce(f.anime_id, 0), coalesce(f.ep_key, ''), f.readied_at,
		       EXISTS (SELECT 1 FROM cache_entry c WHERE c.info_hash = f.info_hash
		               AND (c.file_index = f.file_index OR c.file_index = ?)
		               AND (c.pinned = 1 OR c.kept = 1 OR c.complete = 1))
		       OR EXISTS (SELECT 1 FROM download_queue d WHERE d.anime_id = f.anime_id AND d.ep_key = f.ep_key)
		       OR EXISTS (SELECT 1 FROM download_queue d JOIN file_episode x ON x.anime_id = d.anime_id AND x.ep_key = d.ep_key
		                  WHERE x.info_hash = f.info_hash AND x.file_index = f.file_index)
		FROM torrent_file f
		WHERE f.readied_at IS NOT NULL`, WholeTorrent)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []ReadiedFile
	for rows.Next() {
		var r ReadiedFile
		if err := rows.Scan(&r.InfoHash, &r.FileIndex, &r.AnimeID, &r.EpKey, &r.At, &r.Wanted); err != nil {
			return nil, err
		}
		out = append(out, r)
	}
	return out, rows.Err()
}

func (s *Store) ActiveQueued(ctx context.Context) ([]EpisodeRef, error) {
	rows, err := s.r.QueryContext(ctx, `SELECT anime_id, ep_key FROM download_queue WHERE state = 'active'`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []EpisodeRef
	for rows.Next() {
		var e EpisodeRef
		if err := rows.Scan(&e.AnimeID, &e.EpKey); err != nil {
			return nil, err
		}
		out = append(out, e)
	}
	return out, rows.Err()
}
