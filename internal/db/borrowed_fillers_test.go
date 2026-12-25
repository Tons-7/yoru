package db

import "testing"

func TestLaterSeasonsLoseTheFirstSeriesFillers(t *testing.T) {
	conn := open(t)
	if err := conn.MigrateTo(59); err != nil {
		t.Fatal(err)
	}
	for _, q := range []string{
		`INSERT INTO anime (id, mal_id, title_romaji, episode_count, synced_at) VALUES
			(1, 10, 'Gintama', 201, 0), (2, 20, 'Gintama°', 51, 0), (3, 30, 'Gintama Special', 60, 0)`,
		`INSERT INTO franchise (root_id, anime_id, ordinal) VALUES (1, 1, 1), (1, 2, 2), (1, 3, 3)`,
		`INSERT INTO filler (mal_id, number, kind, user_kind, source, recap) VALUES
			(10, 1, 'filler', NULL, 'animefillerlist', 0), (10, 369, 'filler', NULL, 'animefillerlist', 0),
			(20, 1, 'filler', 'canon', 'animefillerlist', 1), (20, 369, 'filler', NULL, 'animefillerlist', 0),
			(20, 2, 'filler', NULL, 'mal', 0),
			(30, 60, 'filler', NULL, 'animefillerlist', 0)`,
	} {
		if _, err := conn.W.Exec(q); err != nil {
			t.Fatal(err)
		}
	}
	if err := conn.Migrate(); err != nil {
		t.Fatal(err)
	}
	for _, c := range []struct {
		mal, number int
		want        string
	}{{10, 1, "filler//0"}, {10, 369, "filler//0"}, {20, 1, "unknown/canon/1"}, {20, 369, "unknown//0"}, {20, 2, "filler//0"}, {30, 60, "filler//0"}} {
		var got string
		if err := conn.R.QueryRow(`SELECT kind || '/' || coalesce(user_kind, '') || '/' || recap FROM filler WHERE mal_id = ? AND number = ?`,
			c.mal, c.number).Scan(&got); err != nil || got != c.want {
			t.Errorf("show %d episode %d: %q %v, want %q", c.mal, c.number, got, err, c.want)
		}
	}
}
