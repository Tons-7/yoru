package store

import (
	"slices"
	"testing"
)

func (s *Store) statesOf(t *testing.T, episodes ...int) []string {
	t.Helper()
	refs := make([][2]int, len(episodes))
	for i, n := range episodes {
		refs[i] = [2]int{235, n}
	}
	states, err := s.EpisodeStates(t.Context(), refs)
	if err != nil {
		t.Fatal(err)
	}
	out := make([]string, len(refs))
	for i, ref := range refs {
		out[i] = states[ref]
	}
	return out
}

func TestEveryEpisodeInAFileHasItsState(t *testing.T) {
	s, ctx := sharedShow(t)
	s.take(t, "pack", "212", twoParts, 946)
	s.take(t, "pack", "222", threeParts, 953)
	is := func(what string, want ...string) {
		t.Helper()
		if got := s.statesOf(t, 211, 212, 213, 222, 223, 224); !slices.Equal(got, want) {
			t.Fatalf("%s: states %v, want %v", what, got, want)
		}
	}
	is("chosen", StateNone, StateFound, StateFound, StateFound, StateFound, StateFound)
	if err := s.PinPlaying(ctx, 235, "213", "pack", 946); err != nil {
		t.Fatal(err)
	}
	if _, err := s.w.Exec(`UPDATE cache_entry SET kept = 1 WHERE file_index = 946`); err != nil {
		t.Fatal(err)
	}
	is("on its way", StateNone, StateComing, StateComing, StateFound, StateFound, StateFound)
	s.arrived(t, "pack", 946)
	is("arrived", StateNone, StatePC, StatePC, StateFound, StateFound, StateFound)

	s.take(t, "fine213", "213", "[Fine] Detective Conan - 0213.mkv", 0)
	is("with a second copy of 213 chosen", StateNone, StatePC, StatePC, StateFound, StateFound, StateFound)
	if err := s.DropTorrentFile(ctx, "pack", 946); err != nil {
		t.Fatal(err)
	}
	is("without the file", StateNone, StateNone, StateComing, StateFound, StateFound, StateFound)
}

func TestTheWholeLibraryCountsEveryEpisodeInAFile(t *testing.T) {
	s, ctx := sharedShow(t)
	if err := s.SetListStatus(ctx, 235, "CURRENT", -1); err != nil {
		t.Fatal(err)
	}
	s.take(t, "pack", "212", twoParts, 946)
	s.take(t, "pack", "222", threeParts, 953)
	s.arrived(t, "pack", 946)
	s.arrived(t, "pack", 953)
	s.take(t, "fine213", "213", "[Fine] Detective Conan - 0213.mkv", 0)
	s.arrived(t, "fine213", 0)
	items, err := s.WholeLibrary(ctx)
	if err != nil || len(items) != 1 || items[0].OnPC != 5 {
		t.Fatalf("library %+v %v, want 5 episodes on this PC", items, err)
	}
}

func TestUpNextKnowsTheSecondEpisodeOfAFile(t *testing.T) {
	s, ctx := sharedShow(t)
	s.sharedVideo(t, "212")
	if _, err := s.AddUpNext(ctx, 235, 213); err != nil {
		t.Fatal(err)
	}
	items, err := s.UpNext(ctx)
	if err != nil || len(items) != 1 || items[0].State != StatePC || !items[0].Downloaded {
		t.Fatalf("up next %+v %v, want 213 on this PC", items, err)
	}
}

func TestEpisodesTogetherAreThoseTheEndFinishes(t *testing.T) {
	s, ctx := sharedShow(t)
	s.sharedVideo(t, "212")
	for _, c := range []struct {
		episode int
		seconds float64
		want    []int
	}{{212, 0, []int{212, 213}}, {213, 3000, []int{212, 213}}, {213, 1500, nil}, {214, 0, nil}} {
		if got, err := s.EpisodesTogether(ctx, 235, c.episode, c.seconds); err != nil || !slices.Equal(got, c.want) {
			t.Errorf("episode %d of %v s: %v %v, want %v", c.episode, c.seconds, got, err, c.want)
		}
	}
}

func TestUndoingAChangeKeepsTheHalfSeenVideo(t *testing.T) {
	s, ctx := sharedShow(t)
	s.sharedVideo(t, "212")
	s.watchTo(t, "213", 900, 3000)
	before, err := s.Keep(ctx, 235)
	if err != nil {
		t.Fatal(err)
	}
	s.watchTo(t, "213", 2980, 3000)
	for _, n := range []int{212, 213} {
		if _, err := s.MarkWatched(ctx, 235, n); err != nil {
			t.Fatal(err)
		}
	}
	if err := s.UnwatchRun(ctx, 235, 212, 213); err != nil {
		t.Fatal(err)
	}
	if got := s.seenOf(t); len(got) != 0 {
		t.Fatalf("after unmarking both, seen %v", got)
	}
	if err := s.PutBack(ctx, before); err != nil {
		t.Fatal(err)
	}
	if got := s.seenOf(t); len(got) != 0 {
		t.Fatalf("after the undo, seen %v", got)
	}
}

func TestDetailsStampMovesWhenAShowBecomesKnown(t *testing.T) {
	s := newTestStore(t)
	ctx := t.Context()
	if _, err := s.ImportEntries(ctx, []ExportEntry{{AnimeID: 5, Status: "CURRENT", Progress: 1}}); err != nil {
		t.Fatal(err)
	}
	list, details := s.ListStamp(ctx), s.DetailsStamp(ctx)
	if details == "" || details != s.DetailsStamp(ctx) {
		t.Fatalf("stamp %q", details)
	}
	save := func(id int, romaji, status string) {
		t.Helper()
		if _, err := s.ImportList(ctx, []Anime{{ID: id, Romaji: romaji, Status: &status, Synonyms: "[]", Genres: "[]"}}, nil, ImportMerge); err != nil {
			t.Fatal(err)
		}
	}
	save(9, "Elsewhere", "FINISHED")
	if s.DetailsStamp(ctx) != details {
		t.Error("a show that isn't on the list moved the stamp")
	}
	save(5, "Known", "RELEASING")
	known := s.DetailsStamp(ctx)
	if known == details || s.ListStamp(ctx) != list {
		t.Errorf("details %q, then %q; list %q, then %q", details, known, list, s.ListStamp(ctx))
	}
	save(5, "Known", "RELEASING")
	if s.DetailsStamp(ctx) != known {
		t.Error("the same details moved the stamp")
	}
	save(5, "Known", "FINISHED")
	if s.DetailsStamp(ctx) == known {
		t.Error("a finished show left the stamp as it was")
	}
}
