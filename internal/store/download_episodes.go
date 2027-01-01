package store

import "context"

type DownloadEpisode struct {
	Number   int     `json:"number"`
	TitleEN  *string `json:"titleEn,omitempty"`
	TitleJA  *string `json:"titleJa,omitempty"`
	Still    *string `json:"still,omitempty"`
	Watched  bool    `json:"watched,omitempty"`
	Position float64 `json:"position,omitempty"`
	Duration float64 `json:"duration,omitempty"`
	Spoiler  bool    `json:"spoiler,omitempty"`
}

type DownloadShow struct {
	Stills   bool                       `json:"stills"`
	Episodes map[string]DownloadEpisode `json:"episodes"`
}

func (s *Store) DownloadEpisodes(ctx context.Context) (map[int]DownloadShow, error) {
	wanted, err := s.downloadEpisodeKeys(ctx)
	if err != nil {
		return nil, err
	}

	out := make(map[int]DownloadShow, len(wanted))
	for animeID, keys := range wanted {
		eps, err := s.Episodes(ctx, animeID)
		if err != nil {
			if ctx.Err() != nil {
				return nil, err
			}
			continue
		}
		show := DownloadShow{Episodes: map[string]DownloadEpisode{}}
		for _, e := range eps {
			show.Stills = show.Stills || (e.Still != nil && *e.Still != "")
			if !keys[e.EpKey] {
				continue
			}
			d := DownloadEpisode{Number: e.Number, TitleEN: e.TitleEN, TitleJA: e.TitleJA, Still: e.Still,
				Watched: e.Watched, Spoiler: e.Spoiler}
			if e.Resumable {
				d.Position, d.Duration = e.Position, e.Duration
			}
			show.Episodes[e.EpKey] = d
		}
		out[animeID] = show
	}
	return out, nil
}

func (s *Store) downloadEpisodeKeys(ctx context.Context) (map[int]map[string]bool, error) {
	rows, err := s.r.QueryContext(ctx, `
		SELECT anime_id, ep_key FROM torrent_file WHERE selected = 1 AND anime_id IS NOT NULL AND ep_key IS NOT NULL
		UNION
		SELECT anime_id, ep_key FROM file_episode
		UNION
		SELECT anime_id, ep_key FROM download_queue
		UNION
		SELECT anime_id, CAST(episode AS TEXT) FROM release_wait`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	out := map[int]map[string]bool{}
	for rows.Next() {
		var animeID int
		var key string
		if err := rows.Scan(&animeID, &key); err != nil {
			return nil, err
		}
		if out[animeID] == nil {
			out[animeID] = map[string]bool{}
		}
		out[animeID][key] = true
	}
	return out, rows.Err()
}
