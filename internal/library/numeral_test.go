package library

import (
	"context"
	"fmt"
	"slices"
	"testing"

	"yoru/internal/parse"
	"yoru/internal/store"
)

func chainStore(t *testing.T, titles ...[2]string) *store.Store {
	t.Helper()
	st := prefetchStore(t)
	ctx := context.Background()
	tv := "TV"
	var anime []store.Anime
	var rels []store.Relation
	for i, pair := range titles {
		eps := 13
		english := pair[1]
		anime = append(anime, store.Anime{ID: i + 1, Romaji: pair[0], English: &english, Format: &tv,
			StartDate: fmt.Sprintf("20%02d-01-01", 15+i), Episodes: &eps, Synonyms: "[]", Genres: "[]"})
		if i > 0 {
			rels = append(rels, store.Relation{AnimeID: i, RelatedID: i + 1, Kind: "SEQUEL"})
		}
	}
	if _, err := st.ImportList(ctx, anime, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	if err := st.SaveRelations(ctx, nil, rels); err != nil {
		t.Fatal(err)
	}
	if _, err := st.RebuildFranchisesFor(ctx, nil, nil); err != nil {
		t.Fatal(err)
	}
	return st
}

func request(t *testing.T, st *store.Store, animeID, episode int) Request {
	t.Helper()
	ctx := context.Background()
	f := NewFinder(st, fixedIndexer{}, discard())
	titles, _ := st.SearchTitles(ctx, animeID)
	english, _ := st.EnglishTitle(ctx, animeID)
	return f.numbering(ctx, Request{AnimeID: animeID, Episode: episode}, titles, english)
}

func TestNumeralNamesTheSeasonAcrossAFranchise(t *testing.T) {
	st := chainStore(t, [2]string{"Overlord", "Overlord"}, [2]string{"Overlord II", "Overlord II"},
		[2]string{"Overlord III", "Overlord III"}, [2]string{"Overlord IV", "Overlord IV"})
	req := request(t, st, 4, 5)
	if req.Season != 4 {
		t.Fatalf("season = %d, want 4", req.Season)
	}
	for _, name := range []string{
		"[SubsPlease] Overlord IV - 05 (1080p) [A1B2C3D4].mkv",
		"[Erai-raws] Overlord IV - 05 [1080p][Multiple Subtitle]",
		"[Judas] Overlord IV - S04E05 [1080p]",
	} {
		if !verifies(parse.Parse(name), req) {
			t.Errorf("refused %s", name)
		}
	}
	for _, name := range []string{"[SubsPlease] Overlord II - 05 (1080p)", "[SubsPlease] Overlord - 05 (1080p)"} {
		if verifies(parse.Parse(name), req) {
			t.Errorf("accepted %s as season 4's", name)
		}
	}

	first := request(t, st, 1, 5)
	if verifies(parse.Parse("[SubsPlease] Overlord IV - 05 (1080p)"), first) {
		t.Error("season one accepted Overlord IV's episode 5")
	}
	if !verifies(parse.Parse("[SubsPlease] Overlord - 05 (1080p)"), first) {
		t.Error("season one refused its own bare release")
	}
}

func TestDigitNumeralNamesTheSeason(t *testing.T) {
	st := chainStore(t, [2]string{"Kono Subarashii Sekai ni Shukufuku wo!", "KonoSuba"},
		[2]string{"Kono Subarashii Sekai ni Shukufuku wo! 2", "KonoSuba 2"},
		[2]string{"Kono Subarashii Sekai ni Shukufuku wo! 3", "KonoSuba 3"})
	req := request(t, st, 3, 5)
	if req.Season != 3 {
		t.Fatalf("season = %d, want 3", req.Season)
	}
	if !verifies(parse.Parse("[SubsPlease] Kono Subarashii Sekai ni Shukufuku wo! 3 - 05 (1080p)"), req) {
		t.Error("refused the SubsPlease name")
	}
	if verifies(parse.Parse("[SubsPlease] Kono Subarashii Sekai ni Shukufuku wo! 2 - 05 (1080p)"), req) {
		t.Error("accepted season two's")
	}
}

func TestNameNumeralIsNotASeason(t *testing.T) {
	st := chainStore(t, [2]string{"Kaijuu 8-gou", "Kaiju No. 8"})
	req := request(t, st, 1, 5)
	if req.Season != 1 {
		t.Fatalf("season = %d", req.Season)
	}
	if !verifies(parse.Parse("[SubsPlease] Kaiju No. 8 - 05 (1080p)"), req) {
		t.Error("the show's own number was read as a season")
	}
}

func TestNameNumeralAfterASpecialIsNotASeason(t *testing.T) {
	st := prefetchStore(t)
	ctx := context.Background()
	tv, special := "TV", "SPECIAL"
	one, thirteen := 1, 13
	english := "Lord El-Melloi II's Case Files {Rail Zeppelin} Grace note"
	anime := []store.Anime{
		{ID: 1, Romaji: "Lord El-Melloi II-sei no Jikenbo: Rail Zeppelin Grace Note - Hakamori to Neko to Majutsu-shi", Format: &special,
			StartDate: "2018-12-31", Episodes: &one, Synonyms: "[]", Genres: "[]"},
		{ID: 2, Romaji: "Lord El-Melloi II-sei no Jikenbo: Rail Zeppelin Grace Note", English: &english, Format: &tv,
			StartDate: "2019-07-07", Episodes: &thirteen, Synonyms: `["Lord El-Melloi II Case Files", "Досье лорда Эль-Меллоя II"]`, Genres: "[]"},
		{ID: 3, Romaji: "Lord El-Melloi II-sei no Jikenbo: Rail Zeppelin Grace Note Tokubetsu-hen", Format: &special,
			StartDate: "2021-12-31", Episodes: &one, Synonyms: "[]", Genres: "[]"},
	}
	if _, err := st.ImportList(ctx, anime, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	rels := []store.Relation{{AnimeID: 1, RelatedID: 2, Kind: "SEQUEL"}, {AnimeID: 2, RelatedID: 3, Kind: "SEQUEL"}}
	if err := st.SaveRelations(ctx, nil, rels); err != nil {
		t.Fatal(err)
	}
	if _, err := st.RebuildFranchisesFor(ctx, nil, nil); err != nil {
		t.Fatal(err)
	}
	russian := []store.CorpusTitle{{Text: "Досье лорда Эль-Меллоя II", Kind: "synonym", Lang: "ru"}}
	if _, err := st.SaveCorpus(ctx, []store.CorpusEntry{{AniListID: 2, Kind: "TV", Episodes: 13, Titles: russian}}); err != nil {
		t.Fatal(err)
	}
	req := request(t, st, 2, 13)
	if req.Season != 1 {
		t.Fatalf("season = %d; the II is in the name, and only a special came before", req.Season)
	}
	pack := parse.Parse("[GHOST] Lord El-Melloi II Case Files -Rail Zeppelin Grace Note (BD 1080p HEVC 10bit Dual Audio AC3)")
	if numbers := numbersFor(pack, req); !slices.Contains(numbers, 13) {
		t.Fatalf("numbers = %v; the pack's file 13 is episode 13", numbers)
	}
	if !verifies(parse.Parse("[Some-Raws] Lord El-Melloi II - 13 (1080p)"), req) {
		t.Error("a release named by the show's own II was read as season two's")
	}
}

func TestNumeralAfterAnOVAWithoutItIsASeason(t *testing.T) {
	st := prefetchStore(t)
	ctx := context.Background()
	tv, ova := "TV", "OVA"
	two, twelve := 2, 12
	anime := []store.Anime{
		{ID: 1, Romaji: "Hoshizora Keibitai", Format: &ova, StartDate: "2015-04-01", Episodes: &two, Synonyms: "[]", Genres: "[]"},
		{ID: 2, Romaji: "Hoshizora Keibitai II", Format: &tv, StartDate: "2017-04-01", Episodes: &twelve, Synonyms: "[]", Genres: "[]"},
	}
	if _, err := st.ImportList(ctx, anime, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	if err := st.SaveRelations(ctx, nil, []store.Relation{{AnimeID: 1, RelatedID: 2, Kind: "SEQUEL"}}); err != nil {
		t.Fatal(err)
	}
	if _, err := st.RebuildFranchisesFor(ctx, nil, nil); err != nil {
		t.Fatal(err)
	}
	if req := request(t, st, 2, 5); req.Season != 2 {
		t.Fatalf("season = %d; the OVA before it is named without the II, so the II is its season", req.Season)
	}
}

func TestSubtitledSequelAcceptsItsCountedSeason(t *testing.T) {
	st := chainStore(t, [2]string{"Dr. Stone", "Dr. Stone"}, [2]string{"Dr. Stone: Stone Wars", "Dr. Stone: Stone Wars"},
		[2]string{"Dr. Stone: New World", "Dr. Stone: New World"})
	req := request(t, st, 3, 5)
	if req.Season != 1 || req.Counted != 3 {
		t.Fatalf("season = %d counted = %d", req.Season, req.Counted)
	}
	for _, name := range []string{"[SubsPlease] Dr. Stone S3 - 05 (1080p)", "[Erai-raws] Dr. Stone New World - 05 [1080p]"} {
		if !verifies(parse.Parse(name), req) {
			t.Errorf("refused %s", name)
		}
	}
	if verifies(parse.Parse("[SubsPlease] Dr. Stone S2 - 05 (1080p)"), req) {
		t.Error("accepted another season's")
	}
}
