package store

import (
	"context"
	"fmt"
	"strings"
	"testing"
	"time"

	"yoru/internal/metadata"
)

func listedRows(t *testing.T, s *Store) string {
	t.Helper()
	eps, err := s.Episodes(context.Background(), 1)
	if err != nil {
		t.Fatal(err)
	}
	var out []string
	for _, e := range eps {
		mark := ""
		if e.Planned {
			mark = "?"
		}
		if e.Display != e.Number {
			mark += "!"
		}
		out = append(out, fmt.Sprintf("%d%s", e.Number, mark))
	}
	return strings.Join(out, " ")
}

func titled(t *testing.T, s *Store, through int) {
	t.Helper()
	var eps []metadata.Episode
	for n := 1; n <= through; n++ {
		eps = append(eps, metadata.Episode{Number: n, TitleEN: fmt.Sprintf("Title %d", n)})
	}
	if _, err := s.SaveEpisodes(context.Background(), 1, eps); err != nil {
		t.Fatal(err)
	}
}

func TestFoundEpisodesFillAListThatStartsAtOne(t *testing.T) {
	for name, c := range map[string]struct {
		count int
		found []int
		want  string
	}{
		"the first are missing": {6, []int{3, 4, 5}, "1? 2? 3 4 5 6?"},
		"one in the middle":     {4, []int{1, 2, 4}, "1 2 3? 4"},
		"numbered on":           {3, []int{13, 14}, "13 14 15?"},
	} {
		s := newTestStore(t)
		animeWithCount(t, s, 1, 0)
		if _, err := s.SaveDerivedEpisodes(context.Background(), 1, c.found); err != nil {
			t.Fatal(err)
		}
		animeWithCount(t, s, 1, c.count)
		if got := listedRows(t, s); got != c.want {
			t.Errorf("%s: %s, want %s", name, got, c.want)
		}
	}
}

func TestFilledInEpisodesKnowWhatWasWatched(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	animeWithCount(t, s, 1, 5)
	if _, err := s.SaveDerivedEpisodes(ctx, 1, []int{4}); err != nil {
		t.Fatal(err)
	}
	if _, err := s.MarkWatched(ctx, 1, 2); err != nil {
		t.Fatal(err)
	}
	eps, err := s.Episodes(ctx, 1)
	if err != nil || len(eps) != 5 {
		t.Fatalf("%+v, %v", eps, err)
	}
	if !eps[0].Watched || !eps[1].Watched || eps[2].Watched {
		t.Errorf("watched = %v %v %v, want the first two", eps[0].Watched, eps[1].Watched, eps[2].Watched)
	}
}

func TestEpisodesAddedFromTheScheduleKnowTheirState(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedCatalogue(t, s, 1, "RELEASING", 12)
	titled(t, s, 7)
	if _, err := s.w.Exec(`UPDATE anime SET next_episode = 9, next_airing_at = ? WHERE id = 1`, time.Now().Add(48*time.Hour).Unix()); err != nil {
		t.Fatal(err)
	}
	if err := s.RecordTorrent(ctx, TorrentRecord{InfoHash: "aa", EngineID: 1, Name: "Show - 08", AnimeID: 1, EpKey: "8"}); err != nil {
		t.Fatal(err)
	}
	if _, err := s.MarkWatched(ctx, 1, 8); err != nil {
		t.Fatal(err)
	}
	eps, err := s.Episodes(ctx, 1)
	if err != nil || len(eps) != 9 {
		t.Fatalf("%d episodes, %v; want 9", len(eps), err)
	}
	if e := eps[7]; !e.Watched || !e.OnDisk || e.Spoiler {
		t.Errorf("episode 8: watched %v, on disk %v, spoiler %v", e.Watched, e.OnDisk, e.Spoiler)
	}
	if e := eps[8]; e.Watched || e.AirDate == nil {
		t.Errorf("episode 9: watched %v, airs %v", e.Watched, e.AirDate)
	}
}

func TestTheFinaleStaysListedOnceItAired(t *testing.T) {
	today := time.Now().UTC().Format(time.DateOnly)
	later := time.Now().UTC().AddDate(0, 0, 9).Format(time.DateOnly)
	for name, c := range map[string]struct {
		status, ends string
		released     int
		want         int
	}{
		"finished":                 {"FINISHED", "", 0, 12},
		"its last day passed":      {"RELEASING", today, 0, 12},
		"a break, nothing out":     {"RELEASING", later, 0, 10},
		"a break, one more is out": {"RELEASING", "", 11, 11},
		"cancelled":                {"CANCELLED", today, 0, 10},
	} {
		s := newTestStore(t)
		seedCatalogue(t, s, 1, c.status, 12)
		titled(t, s, 10)
		if _, err := s.w.Exec(`UPDATE anime SET end_date = nullif(?, '') WHERE id = 1`, c.ends); err != nil {
			t.Fatal(err)
		}
		if c.released > 0 {
			if err := s.RecordFetched(context.Background(), "aa", 1, c.released); err != nil {
				t.Fatal(err)
			}
		}
		eps, err := s.Episodes(context.Background(), 1)
		if err != nil || len(eps) != c.want {
			t.Errorf("%s: %d episodes, %v; want %d", name, len(eps), err, c.want)
		}
	}
}

func TestAFilmNeverHidesItsOwnDescription(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	film(t, s, 1, "MOVIE", 1, "A girl forgets.", "banner.jpg", "cover.jpg")
	titled(t, s, 1)
	s.SetSetting(ctx, "display.spoilers", SpoilersUnwatched)
	if got := spoilerFlags(t, s); got != "" {
		t.Error("the film's description is hidden on its own page")
	}
	animeWithCount(t, s, 1, 12)
	if got := spoilerFlags(t, s); !strings.Contains(got, "1") {
		t.Errorf("a new series with one episode listed hides %q, want episode 1", got)
	}
}
