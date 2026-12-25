package store

import (
	"context"
	"fmt"
	"testing"

	"yoru/internal/metadata"
)

func fillerTitles(t *testing.T, s *Store) {
	t.Helper()
	ctx := context.Background()
	seedFillerShow(t, s)
	var eps []metadata.Episode
	for n := 1; n <= 6; n++ {
		eps = append(eps, metadata.Episode{Number: n, TitleEN: fmt.Sprintf("Title %d", n)})
	}
	if _, err := s.SaveEpisodes(ctx, 1, eps); err != nil {
		t.Fatal(err)
	}
	s.SetListStatus(ctx, 1, StatusCurrent, -1)
	watch(t, s, 1, 1)
	for n := 1; n <= 6; n++ {
		if _, err := s.AddUpNext(ctx, 1, n); err != nil {
			t.Fatal(err)
		}
	}
}

func upNextHidden(t *testing.T, s *Store) string {
	t.Helper()
	items, err := s.UpNext(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	hidden := ""
	for _, it := range items {
		if it.Spoiler {
			hidden += fmt.Sprint(it.Episode)
		}
	}
	return hidden
}

func TestTheNextEpisodeShownIsTheOneThatPlays(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	fillerTitles(t, s)

	if got, line := spoilerFlags(t, s), upNextHidden(t, s); got != "3456" || line != "3456" {
		t.Errorf("hidden %q and %q in Up next, want 3456 with episode 2 next", got, line)
	}
	if err := s.SetSetting(ctx, "playback.skip_filler", "true"); err != nil {
		t.Fatal(err)
	}
	if got, line := spoilerFlags(t, s), upNextHidden(t, s); got != "56" || line != "56" {
		t.Errorf("hidden %q and %q in Up next, want 56 with episode 4 next", got, line)
	}
}

func TestAnEpisodeStartedOrWatchedKeepsItsTitle(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	fillerTitles(t, s)
	if err := s.SetSetting(ctx, "display.spoilers", SpoilersUnwatched); err != nil {
		t.Fatal(err)
	}
	playThrough(t, s, 1, "5", 0, 200, 1400)
	if _, err := s.w.Exec(`INSERT INTO playback (anime_id, ep_key, last_played_at, watched) VALUES (1, '6', 1, 1)`); err != nil {
		t.Fatal(err)
	}
	if got, line := spoilerFlags(t, s), upNextHidden(t, s); got != "234" || line != "234" {
		t.Errorf("hidden %q and %q in Up next, want 234: 1 and 6 are watched and 5 is started", got, line)
	}
}

func TestASeasonEndingInFillerLeadsToTheNextOne(t *testing.T) {
	ctx := context.Background()
	for _, c := range []struct {
		skip  bool
		after string
		want  string
	}{
		{true, ``, "[{2 1}]"},
		{false, ``, "[{1 5}]"},
		{true, `UPDATE filler SET kind = 'manga-canon' WHERE number = 6`, "[{1 6}]"},
		{true, `DELETE FROM episode WHERE number = 6`, "[{1 6}]"},
		{true, `UPDATE anime SET status = 'RELEASING', next_episode = 6, next_airing_at = unixepoch() + 86400 WHERE id = 1`, "[]"},
	} {
		s := newTestStore(t)
		seedTracked(t, s, 1, 900, 6)
		seedCatalogue(t, s, 2, "FINISHED", 12)
		if _, err := s.w.Exec(`UPDATE anime SET status = 'FINISHED' WHERE id = 1;
			INSERT INTO franchise (anime_id, root_id, ordinal) VALUES (1,1,1), (2,1,2)`); err != nil {
			t.Fatal(err)
		}
		var eps []metadata.Episode
		for n := 1; n <= 6; n++ {
			eps = append(eps, metadata.Episode{Number: n, TitleEN: "Title"})
		}
		if _, err := s.SaveEpisodes(ctx, 1, eps); err != nil {
			t.Fatal(err)
		}
		if _, err := s.SaveFillers(ctx, []metadata.Filler{{MalID: 900, Episode: 5, Kind: "filler"}, {MalID: 900, Episode: 6, Kind: "filler"}}); err != nil {
			t.Fatal(err)
		}
		if err := s.SetSetting(ctx, "playback.skip_filler", fmt.Sprint(c.skip)); err != nil {
			t.Fatal(err)
		}
		if _, err := s.w.Exec(c.after); err != nil {
			t.Fatal(err)
		}
		picks, _, err := s.PlayOrder(ctx, 1, 4, 1)
		if err != nil {
			t.Fatal(err)
		}
		if got := fmt.Sprint(picks); got != c.want {
			t.Errorf("skip filler %v, %q: after episode 4 comes %s, want %s", c.skip, c.after, got, c.want)
		}
	}
}
