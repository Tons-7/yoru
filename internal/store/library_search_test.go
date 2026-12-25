package store

import (
	"context"
	"testing"
)

func TestLibrarySearchFindsWhatTheHeaderFinds(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	native, status := "葬送のフリーレン", "CURRENT"
	shows := []Anime{
		{ID: 1, Romaji: "Re:Zero kara Hajimeru", Synonyms: "[]", Genres: "[]"},
		{ID: 2, Romaji: "Frieren", Native: &native, Synonyms: "[]", Genres: "[]"},
		{ID: 3, Romaji: "Pokemon Horizons", Synonyms: "[]", Genres: "[]"},
		{ID: 4, Romaji: "JoJo's Bizarre Adventure", Synonyms: "[]", Genres: "[]"},
		{ID: 5, Romaji: "100% Something", Synonyms: "[]", Genres: "[]"},
	}
	var entries []Entry
	for _, a := range shows {
		entries = append(entries, Entry{ID: a.ID, AnimeID: a.ID, Status: &status, UpdatedAt: 1000})
	}
	if _, err := s.ImportList(ctx, shows, entries, ImportMerge); err != nil {
		t.Fatal(err)
	}
	for q, want := range map[string]int{
		"re zero": 1, "zero hajime": 1, "葬送": 2, "Pokémon": 3, "jojo’s": 4, "ojo": 4, "100%": 5, "%": 5,
	} {
		page, err := s.Library(ctx, LibraryFilter{Query: q}, Paging{Page: 1, PerPage: 50})
		if err != nil {
			t.Errorf("%q: %v", q, err)
			continue
		}
		if len(page.Items) != 1 || page.Items[0].ID != want || page.Total != 1 {
			t.Errorf("%q found %d of %d, want show %d", q, len(page.Items), page.Total, want)
		}
	}
	for _, q := range []string{"nothing here", `"`, "zero pokemon"} {
		if page, err := s.Library(ctx, LibraryFilter{Query: q}, Paging{Page: 1, PerPage: 50}); err != nil || len(page.Items) != 0 {
			t.Errorf("%q: %d found, %v", q, len(page.Items), err)
		}
	}
	page, err := s.Library(ctx, LibraryFilter{}, Paging{Page: 1, PerPage: 2})
	if err != nil || page.Total != 5 || len(page.Items) != 2 {
		t.Errorf("no search: %d of %d, %v", len(page.Items), page.Total, err)
	}
}

func TestLocalSearchSaysWhetherAShowIsAiring(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	if _, err := s.w.ExecContext(ctx, `
		INSERT INTO anime (id, title_romaji, title_native, status, next_episode, next_airing_at, synced_at)
		VALUES (1, 'Secret Garden', '秘密', 'NOT_YET_RELEASED', 1, 4000000000, 0)`); err != nil {
		t.Fatal(err)
	}
	for _, q := range []string{"secret", "秘密"} {
		got, err := s.SearchLocal(ctx, q, 0)
		if err != nil || len(got) != 1 || got[0].Airing == nil || *got[0].Airing != "NOT_YET_RELEASED" {
			t.Errorf("%q: %+v, %v, want one show that is not out yet", q, got, err)
		}
	}
}

func TestAnAmpersandInAnotherNameIsNotANumber(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	status := "CURRENT"
	shows := []Anime{
		{ID: 1, Romaji: "Gundam 00", Synonyms: "[]", Genres: "[]"},
		{ID: 2, Romaji: "Panty Stocking", Synonyms: `["P \u0026 S"]`, Genres: "[]"},
	}
	entries := []Entry{{ID: 1, AnimeID: 1, Status: &status, UpdatedAt: 1}, {ID: 2, AnimeID: 2, Status: &status, UpdatedAt: 1}}
	if _, err := s.ImportList(ctx, shows, entries, ImportMerge); err != nil {
		t.Fatal(err)
	}
	for q, want := range map[string]int{"00": 1, "26": 0, "& ": 2} {
		page, err := s.Library(ctx, LibraryFilter{Query: q}, Paging{Page: 1, PerPage: 50})
		if err != nil {
			t.Fatal(err)
		}
		found, err := s.SearchLocal(ctx, q, 0)
		if err != nil {
			t.Fatal(err)
		}
		for where, items := range map[string][]LibraryItem{"library": page.Items, "search": found} {
			if want == 0 && len(items) != 0 || want != 0 && (len(items) != 1 || items[0].ID != want) {
				t.Errorf("%s for %q: %+v, want show %d", where, q, items, want)
			}
		}
	}
}

func TestLocalSearchLeavesOutUnlistedAdultShows(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	if _, err := s.w.ExecContext(ctx, `
		INSERT INTO anime (id, title_romaji, title_native, is_adult, synced_at)
		VALUES (1, 'Secret Garden', '秘密', 1, 0), (2, 'Secret Forest', '秘密', 0, 0), (3, 'Secret Island', '秘密', 1, 0)`); err != nil {
		t.Fatal(err)
	}
	if err := s.SetListStatus(ctx, 3, StatusCurrent, -1); err != nil {
		t.Fatal(err)
	}
	for _, q := range []string{"secret", "秘密"} {
		got, err := s.SearchLocal(ctx, q, 0)
		if err != nil || len(got) != 2 || got[0].ID != 3 || got[1].ID != 2 {
			t.Errorf("%q: %+v, %v, want the listed one and the ordinary one", q, got, err)
		}
	}
}
