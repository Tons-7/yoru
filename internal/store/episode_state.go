package store

import (
	"context"
	"encoding/json"
	"strconv"
)

const (
	StatePC     = "pc"
	StateComing = "coming"
	StateStart  = "start"
	StateFound  = "found"
	StateNone   = "none"
)

var stateRanks = []string{StateNone, StateFound, StateStart, StateComing, StatePC}

const episodeStateQuery = `
WITH ids(id) AS (SELECT DISTINCT value FROM json_each(?1)),
known(anime_id, episode, rank) AS (
    SELECT anime_id, episode, 4 FROM local_file
    WHERE anime_id IN (SELECT id FROM ids) AND missing = 0 AND episode > 0
    UNION ALL
    SELECT f.anime_id, CAST(f.ep_key AS INTEGER),
           CASE WHEN max(coalesce(c.complete, 0)) = 1 THEN 4
                WHEN f.selected = 0 THEN 0
                WHEN max(coalesce(c.pinned, 0) + coalesce(c.kept, 0)) > 0 THEN 3
                WHEN coalesce(f.readied_at, t.readied_at, 0) > 0 OR max(coalesce(c.bytes_on_disk, 0)) > 0 THEN 2
                ELSE 1 END
    FROM episode_file f
    JOIN torrent t ON t.info_hash = f.info_hash
    LEFT JOIN cache_entry c ON c.info_hash = f.info_hash
        AND (c.file_index = f.file_index OR f.selected = 1 AND c.file_index = ?2)
    WHERE f.anime_id IN (SELECT id FROM ids) AND f.ep_key <> '' AND f.ep_key NOT GLOB '*[^0-9]*'
    GROUP BY f.info_hash, f.file_index, f.anime_id, f.ep_key
    UNION ALL
    SELECT anime_id, episode, 3 FROM download_queue
    WHERE anime_id IN (SELECT id FROM ids) AND state IN ('pending', 'active', 'paused')
    UNION ALL
    SELECT anime_id, episode, 1 FROM notified_release WHERE anime_id IN (SELECT id FROM ids) AND episode > 0
    UNION ALL
    SELECT anime_id, episode, 1 FROM release_wait WHERE anime_id IN (SELECT id FROM ids)
)
SELECT anime_id, episode, max(rank) FROM known GROUP BY anime_id, episode`

func (s *Store) EpisodesTogether(ctx context.Context, animeID, episode int, seconds float64) ([]int, error) {
	keys, err := inVideo(ctx, s.r, animeID, strconv.Itoa(episode), seconds)
	if err != nil {
		return nil, err
	}
	var out []int
	for _, key := range keys {
		if n, err := strconv.Atoi(key); err == nil {
			out = append(out, n)
		}
	}
	return out, nil
}

func (s *Store) EpisodeStates(ctx context.Context, refs [][2]int) (map[[2]int]string, error) {
	out := make(map[[2]int]string, len(refs))
	if len(refs) == 0 {
		return out, nil
	}
	ids := make([]int, len(refs))
	for i, ref := range refs {
		ids[i], out[ref] = ref[0], StateNone
	}
	list, err := json.Marshal(ids)
	if err != nil {
		return nil, err
	}
	rows, err := s.r.QueryContext(ctx, episodeStateQuery, string(list), WholeTorrent)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	for rows.Next() {
		var ref [2]int
		var rank int
		if err := rows.Scan(&ref[0], &ref[1], &rank); err != nil {
			return nil, err
		}
		if _, asked := out[ref]; asked {
			out[ref] = stateRanks[rank]
		}
	}
	return out, rows.Err()
}
