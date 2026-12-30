package store

import (
	"context"
	"fmt"
	"slices"
	"testing"
	"time"
)

func run(t *testing.T, s *Store, statements ...string) {
	t.Helper()
	for _, q := range statements {
		if _, err := s.w.Exec(q); err != nil {
			t.Fatalf("%s: %v", q, err)
		}
	}
}

func TestEpisodeStates(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedShow(t, s, 1, 12)
	run(t, s,
		`INSERT INTO torrent (info_hash, name, added_at) VALUES ('a', 'a', 1), ('b', 'b', 1), ('c', 'c', 1), ('d', 'd', 1), ('e', 'e', 1), ('f', 'f', 1)`,
		`INSERT INTO torrent_file (info_hash, file_index, path, size_bytes, anime_id, ep_key, selected, readied_at) VALUES
		 ('a', 0, 'a', 1, 1, '1', 1, NULL), ('b', 0, 'b', 1, 1, '2', 1, NULL), ('c', 0, 'c', 1, 1, '3', 1, 5),
		 ('d', 0, 'd', 1, 1, '4', 1, NULL), ('e', 0, 'e', 1, 1, '5', 0, NULL), ('f', 0, 'f', 1, 1, '11', 0, NULL)`,
		`INSERT INTO cache_entry (info_hash, file_index, bytes_on_disk, complete, pinned, last_played_at) VALUES
		 ('a', 0, 9, 1, 1, 1), ('b', 0, 5, 0, 1, 1), ('c', 0, 5, 0, 0, 1), ('f', 0, 9, 1, 0, 1)`,
		`INSERT INTO download_queue (anime_id, ep_key, episode, state, queued_at) VALUES (1, '3', 3, 'failed', 1), (1, '6', 6, 'pending', 1)`,
		`INSERT INTO notified_release (info_hash, anime_id, episode, created_at) VALUES ('z', 1, 7, 1)`,
		`INSERT INTO release_wait (anime_id, episode, first_seen) VALUES (1, 8, 1)`,
		`INSERT INTO local_file (path, size, modified, anime_id, episode, scanned_at, missing) VALUES ('x', 1, 1, 1, 9, 1, 0), ('y', 1, 1, 1, 10, 1, 1)`)

	want := map[int]string{1: StatePC, 2: StateComing, 3: StateStart, 4: StateFound, 5: StateNone, 6: StateComing,
		7: StateFound, 8: StateFound, 9: StatePC, 10: StateNone, 11: StatePC}
	var refs [][2]int
	for episode := range want {
		refs = append(refs, [2]int{1, episode})
	}
	got, err := s.EpisodeStates(ctx, append(refs, [2]int{2, 1}))
	if err != nil {
		t.Fatal(err)
	}
	for episode, state := range want {
		if got[[2]int{1, episode}] != state {
			t.Errorf("episode %d is %q, want %q", episode, got[[2]int{1, episode}], state)
		}
	}
	if got[[2]int{2, 1}] != StateNone || len(got) != len(want)+1 {
		t.Errorf("states = %v", got)
	}
}

func TestPuttingBackAnUnmarkedRun(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedShow(t, s, 1, 12)
	watch(t, s, 1, 12)
	playThrough(t, s, 1, "12", 0, 700, 1400)
	run(t, s, `UPDATE playback SET watched = 1, dismissed = 1`)
	was := entryOf(t, s, 1)
	before, err := s.Keep(ctx, 1)
	if err != nil {
		t.Fatal(err)
	}
	if err := s.UnwatchRun(ctx, 1, 3, 12); err != nil {
		t.Fatal(err)
	}
	if e := entryOf(t, s, 1); e.Progress != 2 || e.Status != "CURRENT" {
		t.Fatalf("after unmarking: %+v", e)
	}
	if err := s.PutBack(ctx, before); err != nil {
		t.Fatal(err)
	}
	now := entryOf(t, s, 1)
	if now.Progress != 12 || now.Status != "COMPLETED" || now.CompletedAt != was.CompletedAt || !now.Dirty || now.Changed <= was.Changed {
		t.Errorf("after undo %+v, before %+v", now, was)
	}
	var position float64
	var watched int
	if err := s.r.QueryRow(`SELECT position_s, watched FROM playback WHERE ep_key = '12'`).Scan(&position, &watched); err != nil {
		t.Fatal(err)
	}
	if position != 700 || watched != 1 {
		t.Errorf("playback is %v, watched %d", position, watched)
	}
}

func TestDateAdded(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedShow(t, s, 1, 12)
	seedShow(t, s, 2, 12)
	if err := s.SetListStatus(ctx, 1, "PLANNING", -1); err != nil {
		t.Fatal(err)
	}
	status := "CURRENT"
	list := []Entry{{ID: 900, AnimeID: 1, Status: &status, UpdatedAt: int(time.Now().Unix()) + 60}, {ID: 901, AnimeID: 2, Status: &status, UpdatedAt: 5}}
	if _, err := s.ImportList(ctx, nil, list, ImportReplace); err != nil {
		t.Fatal(err)
	}
	seedShow(t, s, 3, 12)
	if _, err := s.ApplyRemote(ctx, RemoteEntry{AnimeID: 3, Status: "COMPLETED", Progress: 12}); err != nil {
		t.Fatal(err)
	}
	items, err := s.WholeLibrary(ctx)
	if err != nil || len(items) != 3 {
		t.Fatalf("%d items, err %v", len(items), err)
	}
	if time.Now().Unix()-items[0].Added > 60 || items[0].AddedRank != 900 {
		t.Errorf("a show added here has added %d, rank %d", items[0].Added, items[0].AddedRank)
	}
	if items[1].Added != 0 || items[1].AddedRank != 901 {
		t.Errorf("a show from AniList has added %d, rank %d", items[1].Added, items[1].AddedRank)
	}
	if items[2].Added != 0 || items[2].AddedRank <= 901 {
		t.Errorf("a show from MyAnimeList has added %d, rank %d", items[2].Added, items[2].AddedRank)
	}
}

func TestWholeLibraryOfThousands(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	const shows = 5000
	run(t, s, fmt.Sprintf(`
		WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < %d)
		INSERT INTO anime (id, title_romaji, title_native, synonyms, genres, studios, season, season_year, format, status,
		                   episode_count, cover_url, banner_url, synced_at)
		SELECT i, 'Show ' || i, 'ショー', '["Other","More"]', '["Action","Drama"]', '["Studio"]', 'FALL', 2000 + i %% 26, 'TV', 'FINISHED',
		       12, 'https://s4.anilist.co/' || i || '.jpg', 'https://s4.anilist.co/b' || i || '.jpg', 0 FROM n`, shows),
		`INSERT INTO list_entry (id, anime_id, status, progress, remote_updated_at, local_updated_at)
		 SELECT id, id, 'COMPLETED', 12, 5, 5 FROM anime`,
		`WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 12)
		 INSERT INTO playback (anime_id, ep_key, position_s, duration_s, watched, last_played_at)
		 SELECT id, n.i, 0, 1400, 1, id * 100 + n.i FROM anime, n WHERE id <= 2000`,
		`INSERT INTO local_file (path, size, modified, anime_id, episode, scanned_at) VALUES ('x', 1, 1, 3, 1, 1), ('y', 1, 1, 3, 2, 1)`,
		`INSERT INTO user_anime (anime_id, favourite, updated_at) VALUES (3, 1, 1)`)

	start := time.Now()
	items, err := s.WholeLibrary(ctx)
	took := time.Since(start)
	if err != nil || len(items) != shows {
		t.Fatalf("%d items, err %v", len(items), err)
	}
	t.Logf("%d shows in %v", shows, took)
	if took > 3*time.Second {
		t.Errorf("took %v", took)
	}
	third := items[2]
	if third.ID != 3 || third.OnPC != 2 || !third.Favourite || *third.SeasonYear != 2003 || *third.Season != "FALL" ||
		!slices.Equal(third.Genres, []string{"Action", "Drama"}) || !slices.Equal(third.Synonyms, []string{"Other", "More"}) ||
		third.Resume == nil || third.Resume.LastPlayed != 312 || third.Art == nil || third.Art.Kind != ArtBanner {
		t.Errorf("third show = %+v", third)
	}
	start = time.Now()
	s.ListStamp(ctx)
	s.UpNextStamp(ctx)
	s.DownloadsStamp(ctx)
	s.PrefsStamp(ctx)
	t.Logf("change marks in %v", time.Since(start))
}

func TestArtTakesTheBestKnownPicture(t *testing.T) {
	key, banner, cover := "https://artworks.thetvdb.com/a.jpg", "https://s4.anilist.co/b.jpg", "https://cdn.myanimelist.net/c.jpg"
	stranger := "https://example.org/a.jpg"
	for _, c := range []struct {
		key, banner, cover *string
		kind               string
	}{
		{&key, &banner, &cover, ArtKey}, {nil, &banner, &cover, ArtBanner}, {&stranger, nil, &cover, ArtCover},
	} {
		if art := ArtFor(7, c.key, c.banner, c.cover); art == nil || art.Kind != c.kind {
			t.Errorf("art = %+v, want %s", art, c.kind)
		}
	}
	if ArtFor(7, nil, nil, &stranger) != nil {
		t.Error("a picture from an unknown host was offered")
	}
	for _, link := range []string{"http://s4.anilist.co/a", "https://anilist.co.example.org/a", "https://s4.anilist.co:81/a",
		"https://u@s4.anilist.co/a", "https://127.0.0.1/a", ""} {
		if ArtHost(link) {
			t.Errorf("%q counts as known", link)
		}
	}
}

func TestKeyArtSurvivesAListRefresh(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	banner := "https://s4.anilist.co/b.jpg"
	show := []Anime{{ID: 1, Romaji: "Show", Banner: &banner}}
	if _, err := s.ImportList(ctx, show, nil, ImportMerge); err != nil {
		t.Fatal(err)
	}
	link := "https://artworks.thetvdb.com/a.jpg"
	for _, l := range []string{link, ""} {
		if err := s.KeepKeyArt(ctx, 1, l); err != nil {
			t.Fatal(err)
		}
	}
	show[0].Romaji = "Renamed"
	if _, err := s.ImportList(ctx, show, nil, ImportMerge); err != nil {
		t.Fatal(err)
	}
	sources, err := s.ArtOf(ctx, 1)
	if err != nil || len(sources) != 2 || sources[0].URL != link {
		t.Errorf("sources = %+v, err %v", sources, err)
	}
}
