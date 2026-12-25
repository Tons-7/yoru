package store

import (
	"context"
	"testing"
)

func TestAMALOnlyShowKeepsItsEnglishTitle(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	for _, id := range []int{-5, 6} {
		seedAnime(t, s, id)
		for _, title := range []string{"First", "Second"} {
			if err := s.KeepEnglishTitle(ctx, id, title); err != nil {
				t.Fatal(err)
			}
		}
	}
	if got := s.ShownTitle(ctx, -5); got != "First" {
		t.Errorf("shown as %q, want its English title", got)
	}
	if got := s.ShownTitle(ctx, 6); got != "Show" {
		t.Errorf("an AniList show was renamed to %q", got)
	}
}

func TestRelatedShowsLeaveOutAdultOnesUnlessWanted(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	for id := 1; id <= 4; id++ {
		seedCatalogue(t, s, id, "FINISHED", 12)
	}
	if _, err := s.w.Exec(`UPDATE anime SET is_adult = 1 WHERE id IN (2, 3);
		INSERT INTO list_entry (id, anime_id, status) VALUES (1, 3, 'PLANNING');
		INSERT INTO relation (anime_id, related_id, kind) VALUES (1, 2, 'SIDE_STORY'), (1, 3, 'SIDE_STORY'), (1, 4, 'SIDE_STORY')`); err != nil {
		t.Fatal(err)
	}
	related := func() int {
		rel, err := s.RelatedToShow(ctx, 1)
		if err != nil {
			t.Fatal(err)
		}
		return len(rel)
	}
	all, err := s.Related(ctx, 1)
	if err != nil || len(all) != 3 {
		t.Fatalf("related %+v, %v", all, err)
	}
	if n := related(); n != 2 {
		t.Errorf("%d related shows, want the adult one off the list left out", n)
	}
	if err := s.SetSetting(ctx, "home.adult_picks", "true"); err != nil {
		t.Fatal(err)
	}
	if n := related(); n != 3 {
		t.Errorf("%d related shows with adult ones wanted, want 3", n)
	}
	if err := s.SetSetting(ctx, "home.adult_picks", "false"); err != nil {
		t.Fatal(err)
	}
	if _, err := s.w.Exec(`UPDATE anime SET is_adult = 1 WHERE id = 1`); err != nil {
		t.Fatal(err)
	}
	if n := related(); n != 3 {
		t.Errorf("%d related shows on an adult show's own page, want 3", n)
	}
}
