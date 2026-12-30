package db

import (
	"slices"
	"testing"
)

func TestAnUpdateKeepsTheEpisodesThatShareAFile(t *testing.T) {
	conn := open(t)
	if err := conn.MigrateTo(69); err != nil {
		t.Fatal(err)
	}
	for _, q := range []string{
		`INSERT INTO anime (id, title_romaji, synced_at) VALUES (235, 'Long Show', 1), (7, 'Other', 1)`,
		`INSERT INTO list_entry (id, anime_id, status, progress, local_updated_at) VALUES (1, 235, 'CURRENT', 212, 5)`,
		`INSERT INTO torrent (info_hash, name, added_at) VALUES ('pack', 'pack', 1)`,
		`INSERT INTO torrent_file (info_hash, file_index, path, size_bytes, anime_id, ep_key, selected) VALUES
		 ('pack', 4, 'S08E19-E20.mkv', 9, 235, '212', 1), ('pack', 5, 'S08E21.mkv', 9, 235, '214', 1)`,
		`INSERT INTO file_episode (info_hash, file_index, anime_id, ep_key) VALUES ('pack', 4, 235, '213')`,
		`INSERT INTO playback (anime_id, ep_key, position_s, last_played_at) VALUES (235, '213', 900, 5)`,
		`UPDATE setting SET value = 'false' WHERE key = 'playback.autoplay'`,
	} {
		if _, err := conn.W.Exec(q); err != nil {
			t.Fatalf("%s: %v", q, err)
		}
	}
	for range 2 {
		if err := conn.Migrate(); err != nil {
			t.Fatal(err)
		}
	}
	rows, err := conn.R.Query(`SELECT ep_key FROM episode_file WHERE info_hash = 'pack' AND selected = 1 ORDER BY ep_key`)
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()
	var held []string
	for rows.Next() {
		var key string
		if err := rows.Scan(&key); err != nil {
			t.Fatal(err)
		}
		held = append(held, key)
	}
	if !slices.Equal(held, []string{"212", "213", "214"}) {
		t.Errorf("after the update the files hold %v", held)
	}
	var art *string
	var added, progress, position int
	if err := conn.R.QueryRow(`
		SELECT a.key_art, e.added_at, e.progress, p.position_s FROM anime a
		JOIN list_entry e ON e.anime_id = a.id JOIN playback p ON p.anime_id = a.id`).Scan(&art, &added, &progress, &position); err != nil {
		t.Fatal(err)
	}
	if art != nil || added != 0 || progress != 212 || position != 900 {
		t.Errorf("after the update: art %v, added %d, progress %d, position %d", art, added, progress, position)
	}
	if got := autoPlay(t, conn); got != "false" {
		t.Errorf("the update changed auto play to %q", got)
	}
	if _, err := conn.W.Exec(`DELETE FROM torrent_file WHERE file_index = 4`); err != nil {
		t.Fatal(err)
	}
	var left int
	if err := conn.R.QueryRow(`SELECT count(*) FROM file_episode`).Scan(&left); err != nil || left != 0 {
		t.Errorf("%d episodes point at a file that is gone, %v", left, err)
	}
}
