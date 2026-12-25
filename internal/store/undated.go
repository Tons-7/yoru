package store

import "context"

func (s *Store) undatedNext(ctx context.Context) map[int]int {
	delays, err := s.ShowDelays(ctx)
	if err != nil {
		return nil
	}
	out := map[int]int{}
	ids := []int{}
	for id, d := range delays {
		if d.NowAt == nil {
			out[id] = d.Episode
			ids = append(ids, id)
		}
	}
	ready, err := s.ReadyEpisodes(ctx, ids)
	if err != nil {
		return nil
	}
	for id, episode := range out {
		if ready[[2]int{id, episode}] {
			delete(out, id)
		}
	}
	rows, err := s.r.QueryContext(ctx, breakShows)
	if err != nil {
		return out
	}
	defer rows.Close()
	for rows.Next() {
		var id, episode int
		if rows.Scan(&id, &episode) == nil && (out[id] == 0 || episode < out[id]) {
			out[id] = episode
		}
	}
	return out
}
