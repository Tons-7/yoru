package db

import "testing"

func TestHandPicksOfOneFileAreMarkedForTheirEpisode(t *testing.T) {
	conn := open(t)
	if err := conn.MigrateTo(55); err != nil {
		t.Fatal(err)
	}
	for _, q := range []string{
		`INSERT INTO anime (id, title_romaji, format, episode_count, synced_at) VALUES (1, 'Show', 'TV', 12, 0)`,
		`INSERT INTO torrent (info_hash, name, added_at, manual) VALUES
			('single', 's', 0, 1), ('pack', 'p', 0, 1), ('auto', 'a', 0, 0), ('dropped', 'd', 0, 1)`,
		`INSERT INTO torrent_file (info_hash, file_index, path, size_bytes, anime_id, ep_key, selected) VALUES
			('single', 0, '01.mkv', 1, 1, '1', 1),
			('pack', 0, '02.mkv', 1, 1, '2', 1), ('pack', 1, '03.mkv', 1, 1, '3', 1),
			('auto', 0, '04.mkv', 1, 1, '4', 1),
			('dropped', 0, '05.mkv', 1, 1, '5', 0)`,
	} {
		if _, err := conn.W.Exec(q); err != nil {
			t.Fatal(err)
		}
	}
	if err := conn.Migrate(); err != nil {
		t.Fatal(err)
	}

	rows, err := conn.R.Query(`SELECT info_hash FROM torrent_file WHERE picked = 1`)
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()
	var picked []string
	for rows.Next() {
		var hash string
		if err := rows.Scan(&hash); err != nil {
			t.Fatal(err)
		}
		picked = append(picked, hash)
	}
	if len(picked) != 1 || picked[0] != "single" {
		t.Errorf("picked = %v, want only the single-file hand pick still chosen for its episode", picked)
	}
}
