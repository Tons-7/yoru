package store

import (
	"context"
	"encoding/json"
	"slices"
	"strings"
	"sync"
)

const handResumedKey = "downloads.hand_resumed"

var handResumedMu sync.Mutex

func (s *Store) HandResumed(ctx context.Context) map[string]bool {
	raw, _ := s.Setting(ctx, handResumedKey)
	var list []string
	if raw != "" {
		_ = json.Unmarshal([]byte(raw), &list)
	}
	out := make(map[string]bool, len(list))
	for _, h := range list {
		out[strings.ToLower(h)] = true
	}
	return out
}

func (s *Store) SetHandResumed(ctx context.Context, hash string, on bool) error {
	handResumedMu.Lock()
	defer handResumedMu.Unlock()
	hash = strings.ToLower(hash)
	raw, _ := s.Setting(ctx, handResumedKey)
	var list []string
	if raw != "" {
		_ = json.Unmarshal([]byte(raw), &list)
	}
	list = slices.DeleteFunc(list, func(h string) bool { return strings.EqualFold(h, hash) })
	if on {
		list = append(list, hash)
		if len(list) > 200 {
			list = list[len(list)-200:]
		}
	}
	b, err := json.Marshal(list)
	if err != nil {
		return err
	}
	return s.SetSetting(ctx, handResumedKey, string(b))
}

func (s *Store) TorrentFilePath(ctx context.Context, infoHash string, index int) (name, path string, err error) {
	err = s.r.QueryRowContext(ctx, `
		SELECT t.name, f.path FROM torrent_file f JOIN torrent t ON t.info_hash = f.info_hash
		WHERE lower(f.info_hash) = lower(?) AND f.file_index = ?`, infoHash, index).Scan(&name, &path)
	return name, path, err
}

func (s *Store) RecordedFiles(ctx context.Context, infoHash string) ([]int, error) {
	rows, err := s.r.QueryContext(ctx,
		`SELECT file_index FROM torrent_file WHERE lower(info_hash) = lower(?) AND file_index >= 0 AND path <> ''`, infoHash)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []int
	for rows.Next() {
		var index int
		if err := rows.Scan(&index); err != nil {
			return nil, err
		}
		out = append(out, index)
	}
	return out, rows.Err()
}
