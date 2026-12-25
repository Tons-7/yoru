package db

import "testing"

func TestSavedEpisodeTitlesGetApostrophes(t *testing.T) {
	conn := open(t)
	if err := conn.MigrateTo(58); err != nil {
		t.Fatal(err)
	}
	for _, q := range []string{
		`INSERT INTO anime (id, title_romaji, synced_at) VALUES (1, 'Show', 0)`,
		"INSERT INTO episode (anime_id, ep_key, number, title_en) VALUES (1, '1', 1, 'The Journey`s End'), (1, '2', 2, 'Plain'), (1, '3', 3, NULL)",
	} {
		if _, err := conn.W.Exec(q); err != nil {
			t.Fatal(err)
		}
	}
	if err := conn.Migrate(); err != nil {
		t.Fatal(err)
	}
	for number, want := range map[int]string{1: "The Journey's End", 2: "Plain", 3: ""} {
		var got string
		if err := conn.R.QueryRow(`SELECT coalesce(title_en, '') FROM episode WHERE number = ?`, number).Scan(&got); err != nil || got != want {
			t.Errorf("episode %d = %q, %v; want %q", number, got, err, want)
		}
	}
}
