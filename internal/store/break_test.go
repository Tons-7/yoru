package store

import (
	"context"
	"testing"
	"time"

	"yoru/internal/metadata"
)

const day = 86400

func breakShow(t *testing.T, lastAired time.Duration, titlesThrough int) *Store {
	t.Helper()
	s := newTestStore(t)
	seedCatalogue(t, s, 1, "RELEASING", 24)
	var eps []metadata.Episode
	for n := 1; n <= titlesThrough; n++ {
		e := metadata.Episode{Number: n, TitleEN: "Title"}
		if n <= 12 {
			e.AirDate = time.Now().Add(-lastAired).Unix() - int64(12-n)*7*day
		}
		eps = append(eps, e)
	}
	if _, err := s.SaveEpisodes(context.Background(), 1, eps); err != nil {
		t.Fatal(err)
	}
	watchingAt(t, s, "CURRENT", 12, 1000)
	return s
}

func TestAShowOnABreakOffersNothingNew(t *testing.T) {
	ctx := context.Background()
	for _, titles := range []int{12, 24} {
		s := breakShow(t, 30*24*time.Hour, titles)
		if aired, _ := s.EpisodeAired(ctx, 1, 13); aired {
			t.Errorf("%d titles: episode 13 counts as out", titles)
		}
		if aired, _ := s.EpisodeAired(ctx, 1, 12); !aired {
			t.Errorf("%d titles: episode 12 is out", titles)
		}
		if next, _ := s.NextEpisode(ctx, 1, 12); next != 0 {
			t.Errorf("%d titles: episode %d comes next, during the break", titles, next)
		}
		if got := resumeKey(t, s); got != "" {
			t.Errorf("%d titles: Continue watching offers %q", titles, got)
		}
		page, err := s.Library(ctx, LibraryFilter{}, Paging{Page: 1, PerPage: 10})
		if err != nil || len(page.Items) != 1 {
			t.Fatalf("library %+v, %v", page, err)
		}
		if got := deref(page.Items[0].NextEpisode); got != 13 {
			t.Errorf("%d titles: the library says %d is still to come, want 13", titles, got)
		}
	}
}

func TestAnyProofOfANewEpisodeEndsTheBreak(t *testing.T) {
	ctx := context.Background()
	for name, proof := range map[string]string{
		"a date":            `UPDATE anime SET next_episode = 14, next_airing_at = unixepoch() + 86400`,
		"a release":         `INSERT INTO notified_release (info_hash, anime_id, episode, created_at) VALUES ('aa', 1, 13, 1)`,
		"a file on the PC":  `INSERT INTO local_file (path, size, modified, scanned_at, anime_id, episode) VALUES ('13.mkv', 1, 1, 1, 1, 13)`,
		"a download":        `INSERT INTO torrent_file (info_hash, file_index, path, size_bytes, anime_id, ep_key, selected) VALUES ('aa', 0, '13.mkv', 1, 1, '13', 1)`,
		"a release listing": `INSERT INTO episode (anime_id, ep_key, number, is_special) VALUES (1, '13', 13, 0)`,
		"the show ended":    `UPDATE anime SET status = 'FINISHED'`,
	} {
		s := breakShow(t, 30*24*time.Hour, 12)
		if name == "a download" {
			if _, err := s.w.Exec(`INSERT INTO torrent (info_hash, name, added_at) VALUES ('aa', 'aa', 1)`); err != nil {
				t.Fatal(err)
			}
		}
		if _, err := s.w.Exec(proof); err != nil {
			t.Fatalf("%s: %v", name, err)
		}
		if aired, _ := s.EpisodeAired(ctx, 1, 13); !aired {
			t.Errorf("%s: episode 13 is still held back", name)
		}
	}
}

func TestAWeeklyShowWithoutADateIsNotOnABreak(t *testing.T) {
	ctx := context.Background()
	s := breakShow(t, 8*24*time.Hour, 12)
	if next, _ := s.NextEpisode(ctx, 1, 12); next != 13 {
		t.Errorf("next = %d a week after episode 12, want 13", next)
	}
	if got := resumeKey(t, s); got != "next" {
		t.Errorf("Continue watching offers %q, want the next episode", got)
	}
	s = newTestStore(t)
	seedCatalogue(t, s, 1, "RELEASING", 24)
	if next, _ := s.NextEpisode(ctx, 1, 12); next != 13 {
		t.Errorf("next = %d without any episode data, want 13", next)
	}
}

func TestADelayOfAShowNotStartedYetIsKept(t *testing.T) {
	ctx := context.Background()
	for status, want := range map[string]int{"NOT_YET_RELEASED": 1, "HIATUS": 1, "RELEASING": 1, "FINISHED": 0} {
		s := newTestStore(t)
		seedCatalogue(t, s, 1, status, 12)
		if _, err := s.w.Exec(`UPDATE anime SET next_episode = 1, next_airing_at = unixepoch() + 86400`); err != nil {
			t.Fatal(err)
		}
		if _, err := s.w.Exec(`UPDATE anime SET next_episode = NULL, next_airing_at = NULL`); err != nil {
			t.Fatal(err)
		}
		delays, err := s.UnannouncedDelays(ctx)
		if err != nil {
			t.Fatal(err)
		}
		if len(delays) != want {
			t.Errorf("%s: %d delays, want %d", status, len(delays), want)
		}
	}
}

func TestADelayThatIsOverIsNotAnnounced(t *testing.T) {
	ctx := context.Background()
	s := newTestStore(t)
	for id := 1; id <= 5; id++ {
		seedCatalogue(t, s, id, "RELEASING", 12)
	}
	if _, err := s.w.Exec(`
		INSERT INTO airing_delay (anime_id, episode, was_at, now_at, seen_at) VALUES
		(1, 5, 1, NULL, 1), (2, 5, 1, unixepoch() + 86400, 1), (3, 5, 1, unixepoch() - 60, 1), (4, 5, 1, NULL, 1), (5, 5, 1, NULL, 1);
		UPDATE anime SET status = 'FINISHED' WHERE id = 4;
		UPDATE anime SET next_episode = 6 WHERE id = 5`); err != nil {
		t.Fatal(err)
	}
	delays, err := s.UnannouncedDelays(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if len(delays) != 2 || delays[0].AnimeID+delays[1].AnimeID != 3 {
		t.Errorf("announces %+v, want the delays of shows 1 and 2 only", delays)
	}
}

func TestLaterEpisodesOfAnAiringShowGetTheirOwnDays(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedCatalogue(t, s, 1, "RELEASING", 8)
	var eps []metadata.Episode
	for n := 1; n <= 8; n++ {
		eps = append(eps, metadata.Episode{Number: n, TitleEN: "Title"})
	}
	if _, err := s.SaveEpisodes(ctx, 1, eps); err != nil {
		t.Fatal(err)
	}
	at := time.Now().Unix() + 2*day
	if _, err := s.w.Exec(`UPDATE anime SET next_episode = 5, next_airing_at = ?`, at); err != nil {
		t.Fatal(err)
	}
	list, err := s.Episodes(ctx, 1)
	if err != nil {
		t.Fatal(err)
	}
	for _, e := range list {
		if e.Number >= 5 && (e.AirDate == nil || *e.AirDate != at+int64(e.Number-5)*7*day) {
			t.Errorf("episode %d airs at %v, want %d weeks after episode 5", e.Number, e.AirDate, e.Number-5)
		}
	}
}
