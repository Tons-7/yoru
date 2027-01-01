package store

import (
	"context"
	"slices"
	"strings"
	"time"
)

type DownloadPart struct {
	AnimeID   int      `json:"animeId,omitempty"`
	Title     string   `json:"title,omitempty"`
	Cover     *string  `json:"cover,omitempty"`
	EpKey     string   `json:"epKey"`
	Also      []string `json:"also,omitempty"`
	FileIndex int      `json:"fileIndex"`
	Size      int64    `json:"size"`
	Done      int64    `json:"done"`
	Complete  bool     `json:"complete"`
	Kept      bool     `json:"kept"`
	Pinned    bool     `json:"pinned"`
	Paused    bool     `json:"paused"`
	Readied   int64    `json:"readiedUntil,omitempty"`
}

func (p DownloadPart) Holds(animeID int, epKey string) bool {
	return p.AnimeID == animeID && (p.EpKey == epKey || slices.Contains(p.Also, epKey))
}

func stoppedDownload(file string) string {
	return strings.ReplaceAll(`(EXISTS (SELECT 1 FROM download_queue q
		    WHERE q.anime_id = $.anime_id AND q.ep_key = $.ep_key AND q.state IN ('failed', 'paused')
		      AND lower(q.info_hash) = lower($.info_hash))
		OR ($.picked <= 0 AND NOT EXISTS (SELECT 1 FROM download_queue q
		    WHERE q.anime_id = $.anime_id AND q.ep_key = $.ep_key AND q.state IN ('pending', 'active'))))`, "$", file)
}

var backAgain = `(f.selected = 0
		AND EXISTS (SELECT 1 FROM cache_entry o WHERE o.info_hash = f.info_hash AND o.file_index = f.file_index AND o.complete = 1)
		AND EXISTS (SELECT 1 FROM torrent_file s
		            WHERE s.anime_id = f.anime_id AND s.ep_key = f.ep_key AND s.selected = 1
		              AND NOT EXISTS (SELECT 1 FROM cache_entry n WHERE n.info_hash = s.info_hash
		                              AND n.file_index = s.file_index AND (n.complete = 1 OR n.pinned = 1))
		              AND ` + stoppedDownload("s") + `))`

func (s *Store) DownloadParts(ctx context.Context) (map[string][]DownloadPart, error) {
	mode := s.TitleMode(ctx, 0)
	also, err := s.alsoInFiles(ctx)
	if err != nil {
		return nil, err
	}
	rows, err := s.r.QueryContext(ctx, `
		SELECT f.info_hash, coalesce(f.anime_id, 0), a.title_romaji, a.title_english, a.cover_url,
		       f.ep_key, f.file_index, f.size_bytes,
		       coalesce(max(c.complete), 0), coalesce(max(c.kept), 0), coalesce(max(c.pinned), 0), coalesce(f.readied_at, 0)
		FROM torrent_file f
		LEFT JOIN anime a ON a.id = f.anime_id
		LEFT JOIN cache_entry c ON c.info_hash = f.info_hash AND (c.file_index = f.file_index OR c.file_index = ?)
		WHERE (f.selected = 1 OR `+backAgain+` OR `+heldForAnother+`) AND f.ep_key IS NOT NULL
		GROUP BY f.info_hash, f.file_index
		ORDER BY f.info_hash, f.anime_id, CAST(f.ep_key AS INTEGER), f.file_index`, WholeTorrent)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := map[string][]DownloadPart{}
	for rows.Next() {
		var hash string
		var p DownloadPart
		var romaji, english *string
		var complete, kept, pinned int
		var readied int64
		if err := rows.Scan(&hash, &p.AnimeID, &romaji, &english, &p.Cover, &p.EpKey, &p.FileIndex, &p.Size,
			&complete, &kept, &pinned, &readied); err != nil {
			return nil, err
		}
		if romaji != nil {
			p.Title = PickTitle(mode, *romaji, english)
		}
		if more := also[FileRef{hash, p.FileIndex}]; len(more) > 0 {
			keys := inOrder(append([]string{p.EpKey}, more...))
			p.EpKey, p.Also = keys[0], keys[1:]
		}
		p.Complete, p.Kept, p.Pinned = complete == 1, kept == 1, pinned == 1
		if readied > 0 && !p.Complete && !p.Kept && !p.Pinned {
			p.Readied = time.Unix(readied, 0).Add(ReadiedKeep).UnixMilli()
		}
		hash = strings.ToLower(hash)
		out[hash] = append(out[hash], p)
	}
	return out, rows.Err()
}
