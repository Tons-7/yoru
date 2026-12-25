package library

import (
	"context"
	"fmt"
	"io"
	"log/slog"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"yoru/internal/indexer"
	"yoru/internal/match"
	"yoru/internal/score"
	"yoru/internal/store"
	"yoru/internal/torrent"
)

func linkedStore(t *testing.T, anime []store.Anime, kinds ...string) *store.Store {
	t.Helper()
	st := openStore(t)
	ctx := context.Background()
	if _, err := st.ImportList(ctx, anime, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	var rels []store.Relation
	for i, kind := range kinds {
		rels = append(rels, store.Relation{AnimeID: anime[i].ID, RelatedID: anime[i+1].ID, Kind: kind})
	}
	if err := st.SaveRelations(ctx, nil, rels); err != nil {
		t.Fatal(err)
	}
	if _, err := st.RebuildFranchisesFor(ctx, nil, nil); err != nil {
		t.Fatal(err)
	}
	return st
}

func findIn(t *testing.T, st *store.Store, id, episode int, results ...indexer.Torrent) Candidates {
	t.Helper()
	f := NewFinder(st, fixedIndexer{results: results}, slog.New(slog.NewTextHandler(io.Discard, nil)))
	got, err := f.Find(context.Background(), Request{AnimeID: id, Episode: episode, Prefs: score.DefaultPreferences()})
	if err != nil {
		t.Fatal(err)
	}
	return got
}

func seasonFiles(extra ...string) []torrent.File {
	var files []torrent.File
	for ep := 1; ep <= 12; ep++ {
		files = append(files, torrent.File{Name: fmt.Sprintf("Pack/[Group] Star Harbor - S01E%02d.mkv", ep), Length: 700 << 20})
	}
	for _, name := range extra {
		files = append(files, torrent.File{Name: "Pack/" + name, Length: 3 << 30})
	}
	return files
}

const harborShow, harborFilm, harborSpecial = 1, 2, 3

func harborStore(t *testing.T) *store.Store {
	t.Helper()
	return linkedStore(t, []store.Anime{
		entryOf(harborShow, "TV", "Star Harbor", "", "2015-01-01", 12, 24),
		entryOf(harborFilm, "MOVIE", "Star Harbor: Midnight Voyage", "", "2016-01-01", 1, 100),
		entryOf(harborSpecial, "SPECIAL", "Star Harbor: Lantern Festival", "", "2016-06-01", 1, 24),
	}, "SEQUEL", "SIDE_STORY")
}

func TestAFilmNeverPlaysTheShowsFirstEpisodeFromAPack(t *testing.T) {
	st := harborStore(t)
	packs := []string{
		"[Group] Star Harbor (Season 1 + Special + Movie) [BD 1080p]",
		"[Group] Star Harbor + Movies + OVA [BD 1080p]",
	}
	cases := []struct {
		name  string
		files []torrent.File
		want  string
	}{
		{"the film by its own words", seasonFiles("[Group] Star Harbor - Midnight Voyage.mkv", "[Group] Star Harbor - SP1.mkv"), "Midnight Voyage"},
		{"the only file called a movie", seasonFiles("[Group] Star Harbor Movie.mkv", "[Group] Star Harbor - SP1.mkv"), "Movie.mkv"},
		{"the only file without a number", seasonFiles("[Group] Star Harbor.mkv"), "Harbor.mkv"},
		{"a season alone", seasonFiles(), ""},
		{"a season and its special", seasonFiles("[Group] Star Harbor - SP1.mkv"), ""},
	}
	for _, pack := range packs {
		got := findIn(t, st, harborFilm, 1, sized("pack", pack, 90, 12))
		r := byHash(t, got, "pack")
		for _, c := range cases {
			f, _, ok := pickFile(c.files, r)
			if ok != (c.want != "") || !strings.Contains(f.Name, c.want) {
				t.Errorf("%s, %s: picked %q (%v), want %q", pack, c.name, f.Name, ok, c.want)
			}
		}
	}
}

func TestASpecialIsNotTheShowsFirstEpisodeWhenThePackHasNoSpecialFile(t *testing.T) {
	got := findIn(t, harborStore(t), harborSpecial, 1, sized("pack", "[Group] Star Harbor (Season 1 + Special) [BD 1080p]", 90, 12))
	r := byHash(t, got, "pack")
	if f, _, ok := pickFile(seasonFiles(), r); ok {
		t.Errorf("picked %q for the special", f.Name)
	}
	if f, _, ok := pickFile(seasonFiles("[Group] Star Harbor - SP1.mkv", "[Group] Star Harbor - SP2.mkv"), r); ok {
		t.Errorf("picked %q though two files could be the special", f.Name)
	}
	if f, _, ok := pickFile(seasonFiles("[Group] Star Harbor - SP1.mkv", "[Group] Star Harbor - Lantern Festival.mkv"), r); !ok || !strings.Contains(f.Name, "Lantern") {
		t.Errorf("picked %q (%v), want the file named after the special", f.Name, ok)
	}
}

func TestAFilmsOwnReleaseIsStillPlayedWhateverElseItHolds(t *testing.T) {
	got := findIn(t, harborStore(t), harborFilm, 1, sized("own", "[Group] Star Harbor Movie Midnight Voyage [BD 1080p]", 9, 8))
	r := byHash(t, got, "own")
	cases := map[string][]torrent.File{
		"film.mkv":            {{Name: "film.mkv", Length: 8 << 30}, {Name: "interview.mkv", Length: 7 << 30}},
		"Star Harbor 01.mkv":  {{Name: "Star Harbor 01.mkv", Length: 8 << 30}},
		"Midnight Voyage.mkv": {{Name: "Midnight Voyage.mkv", Length: 8 << 30}, {Name: "Midnight Voyage (720p).mkv", Length: 2 << 30}},
		"feature.mkv":         {{Name: "D/feature.mkv", Length: 8 << 30}, {Name: "D/b.mkv", Length: 3 << 30}, {Name: "D/extras/Making of the Movie.mkv", Length: 3 << 30}, {Name: "D/Movie Trailer Reel.mkv", Length: 1 << 28}},
	}
	for want, files := range cases {
		if f, _, ok := pickFile(files, r); !ok || !strings.HasSuffix(f.Name, want) {
			t.Errorf("picked %q (%v), want %q", f.Name, ok, want)
		}
	}
}

func TestAFilmsOwnReleaseComesBeforeTheShowsSeason(t *testing.T) {
	got := findIn(t, harborStore(t), harborFilm, 1,
		sized("season", "[Group] Star Harbor (01-12) [BD 1080p] [Batch]", 90, 9),
		sized("s1", "[Group] Star Harbor S01 [BD 1080p]", 80, 9),
		sized("film", "[Group] Star Harbor Movie: Midnight Voyage [BD 1080p]", 20, 4),
	)
	if got.Best == nil || got.Best.Torrent.InfoHash != "film" {
		t.Errorf("best = %+v, want the film's own release", got.Best)
	}
	for _, hash := range []string{"season", "s1"} {
		for _, r := range got.Results {
			if r.Torrent.InfoHash == hash && r.Confirmed {
				t.Errorf("%q is taken as a sure copy of the film", r.Torrent.Title)
			}
		}
	}
}

func TestATelevisionArcOfAFilmIsNotTheFilm(t *testing.T) {
	st := linkedStore(t, []store.Anime{
		seriesEntry(1, "Ember Blade", "", "2019-01-01", 26),
		entryOf(2, "MOVIE", "Ember Blade: Endless Train", "", "2020-01-01", 1, 110),
		seriesEntry(3, "Ember Blade: Endless Train Arc", "", "2021-01-01", 7),
		seriesEntry(4, "Ember Blade: Lantern District Arc", "", "2022-01-01", 11),
	}, "SEQUEL", "SEQUEL", "SEQUEL")
	arc := sized("arc", "[Group] Ember Blade - Endless Train Arc - 03 [1080p]", 90, 1.4)
	own := sized("own", "[Group] Ember Blade - 03 [1080p]", 20, 1.4)

	if have := kept(findIn(t, st, 1, 3, arc, own)); have["arc"] || !have["own"] {
		t.Errorf("season 1 episode 3 kept %v, want only its own release", have)
	}
	if have := kept(findIn(t, st, 3, 3, arc)); !have["arc"] {
		t.Error("the arc lost its own release")
	}
}

func TestAnEnglishNameOnlyLaterSeasonsHaveIsNotAnotherShow(t *testing.T) {
	st := linkedStore(t, []store.Anime{
		seriesEntry(1, "Hoshi no Minato", "", "2015-01-01", 12),
		seriesEntry(2, "Hoshi no Minato 2nd Season", "Star Harbor Season 2", "2016-01-01", 12),
		seriesEntry(3, "Hoshi no Minato 3rd Season", "Star Harbor Season 3", "2017-01-01", 12),
		entryOf(4, "MOVIE", "Hoshi no Minato Movie", "", "2018-01-01", 1, 90),
	}, "SEQUEL", "SEQUEL", "SEQUEL")
	got := findIn(t, st, 1, 3, sized("both", "[Group] Hoshi no Minato | Star Harbor - 03 [1080p]", 20, 1.4))
	if !kept(got)["both"] {
		t.Error("the first season lost a release that also carries the English name")
	}
}

func TestAnOvaInPartsIsNotTheShowsEpisode(t *testing.T) {
	st := linkedStore(t, []store.Anime{
		entryOf(1, "TV", "Kyojin Wall", "", "2013-01-01", 25, 24),
		entryOf(2, "OVA", "Kyojin Wall: Kuinaki Sentaku", "", "2014-01-01", 2, 24),
	}, "SIDE_STORY")
	got := findIn(t, st, 2, 1,
		sized("tv", "[Group] Kyojin Wall - 01 [1080p]", 90, 1.4),
		sized("scene", "Kyojin.Wall.S01E01.1080p.WEB-DL-GRP", 80, 1.4),
		sized("oad", "[Group] Kyojin Wall OAD - 01 [1080p]", 10, 1.4),
		sized("named", "[Group] Kyojin Wall - Kuinaki Sentaku - 01 [1080p]", 9, 1.4),
	)
	have := kept(got)
	if have["tv"] || have["scene"] {
		t.Errorf("the show's episode 1 was offered for the OVA: %v", have)
	}
	if !have["oad"] || !have["named"] {
		t.Errorf("the OVA's own releases were dropped: %v", have)
	}
}

const kizu1, kizu2, kizu3 = 9260, 21399, 21400

func kizuStore(t *testing.T) *store.Store {
	t.Helper()
	return linkedStore(t, []store.Anime{
		entryOf(kizu1, "MOVIE", "Kizumonogatari I: Tekketsu-hen", "Kizumonogatari Part 1: Tekketsu", "2016-01-08", 1, 64),
		entryOf(kizu2, "MOVIE", "Kizumonogatari II: Nekketsu-hen", "Kizumonogatari Part 2: Nekketsu", "2016-08-19", 1, 68),
		entryOf(kizu3, "MOVIE", "Kizumonogatari III: Reiketsu-hen", "Kizumonogatari Part 3: Reiketsu", "2017-01-06", 1, 83),
	}, "SEQUEL", "SEQUEL")
}

func TestFilmsNumberedInRomanAreASeries(t *testing.T) {
	st := kizuStore(t)
	files := map[string][]torrent.File{
		"words": {
			{Name: "Kizumonogatari I - Tekketsu-hen.mkv", Length: 5 << 30},
			{Name: "Kizumonogatari II - Nekketsu-hen.mkv", Length: 6 << 30},
			{Name: "Kizumonogatari III - Reiketsu-hen.mkv", Length: 8 << 30},
		},
		"numerals": {
			{Name: "[Group] Kizumonogatari I [BD].mkv", Length: 5 << 30},
			{Name: "[Group] Kizumonogatari II [BD].mkv", Length: 6 << 30},
			{Name: "[Group] Kizumonogatari III [BD].mkv", Length: 8 << 30},
		},
		"numbers": {
			{Name: "[Group] Kizumonogatari - 01 [BD].mkv", Length: 5 << 30},
			{Name: "[Group] Kizumonogatari - 02 [BD].mkv", Length: 6 << 30},
			{Name: "[Group] Kizumonogatari - 03 [BD].mkv", Length: 8 << 30},
		},
	}
	for want, id := range []int{kizu1, kizu2, kizu3} {
		got := findIn(t, st, id, 1,
			sized("pack", "[Group] Kizumonogatari I-III [BD 1080p]", 30, 19),
			sized("two", "[Group] Kizumonogatari II [BD 1080p]", 30, 6),
		)
		r := byHash(t, got, "pack")
		for kind, list := range files {
			if f, i, ok := pickFile(list, r); !ok || i != want {
				t.Errorf("film %d by %s: picked %q (%v)", want+1, kind, f.Name, ok)
			}
		}
		if two := byHash(t, got, "two"); two.WrongFilm != (id != kizu2) {
			t.Errorf("film %d: the second film's release wrong=%v", want+1, two.WrongFilm)
		}
	}
}

func TestAWebSeriesWithoutACountIsNotAFilm(t *testing.T) {
	unknown := entryOf(1, "ONA", "Paper Moon: Origin", "", "2026-01-01", 1, 24)
	unknown.Episodes = nil
	st := linkedStore(t, []store.Anime{
		unknown, entryOf(2, "SPECIAL", "Paper Moon: Prologue", "", "2025-12-01", 1, 24),
	}, "PREQUEL")
	got := findIn(t, st, 1, 1,
		sized("five", "[Group] Paper Moon Origin - 05 [1080p]", 90, 1.4),
		sized("one", "[Group] Paper Moon Origin - 01 [1080p]", 20, 1.4),
	)
	if got.Best == nil || got.Best.Torrent.InfoHash != "one" || kept(got)["five"] {
		t.Errorf("best = %+v, kept %v; want episode 1 alone", got.Best, kept(got))
	}
}

func TestAStatedYearTellsTwoShowsOfOneNameApart(t *testing.T) {
	st := openStore(t)
	year := func(a store.Anime, y int) store.Anime { a.SeasonYear = &y; return a }
	if _, err := st.ImportList(context.Background(), []store.Anime{
		year(seriesEntry(1, "Fruits Basket", "Fruits Basket", "2001-07-05", 26), 2001),
		year(seriesEntry(2, "Fruits Basket: 1st Season", "Fruits Basket (2019)", "2019-04-06", 25), 2019),
	}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	releases := []indexer.Torrent{
		sized("remake", "[Group] Fruits Basket (2019) - 05 [1080p]", 90, 1.4),
		sized("scene", "Fruits.Basket.2019.S01E05.1080p.WEB-DL-GRP", 90, 1.4),
		sized("old", "[Group] Fruits Basket (2001) - 05 [480p]", 20, 0.3),
		sized("disc", "[Group] Fruits Basket (2002) - 05 [576p]", 20, 0.4),
		sized("plain", "[Group] Fruits Basket - 05 [480p]", 20, 0.3),
	}
	for id, want := range map[int][]string{1: {"disc", "old", "plain"}, 2: {"plain", "remake", "scene"}} {
		got := findIn(t, st, id, 5, releases...)
		var right []string
		for _, r := range got.Results {
			if !r.WrongShow {
				right = append(right, r.Torrent.InfoHash)
			}
		}
		slices.Sort(right)
		if !slices.Equal(right, want) {
			t.Errorf("show %d takes %v, want %v", id, right, want)
		}
	}
}

func TestAFileWithAYearGoesToThatYearsShow(t *testing.T) {
	ix := match.NewIndex()
	ix.Add(match.Media{ID: 1, Titles: []string{"Fruits Basket"}, Year: 2001, Episodes: 26})
	ix.Add(match.Media{ID: 2, Titles: []string{"Fruits Basket (2019)", "Fruits Basket"}, Year: 2019, Episodes: 25})
	ix.Add(match.Media{ID: 3, Titles: []string{"Quiet Lighthouse"}, Year: 2009, Episodes: 12})
	for path, want := range map[string]int{
		"lib/Fruits Basket (2019) - 05.mkv":                          2,
		"lib/Fruits Basket (2001)/Fruits Basket - 05.mkv":            1,
		"lib/Fruits Basket (2019)/Season 1/Fruits Basket S01E05.mkv": 2,
		"lib/Quiet Lighthouse (2014) - 05.mkv":                       3,
	} {
		f := &store.LocalFile{Path: filepath.FromSlash(path)}
		if !identify(f, ix, nil) || f.AnimeID != want {
			t.Errorf("%s went to %d, want %d", path, f.AnimeID, want)
		}
	}
}

func TestALoneVOrXIsNotASeason(t *testing.T) {
	st := openStore(t)
	if _, err := st.ImportList(context.Background(), []store.Anime{
		seriesEntry(1, "Triage X", "", "2015-04-08", 10),
		seriesEntry(2, "Overlord IV", "", "2022-07-05", 13),
	}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	got := findIn(t, st, 1, 5,
		sized("episode", "Triage X S01E05 1080p BluRay-GRP", 50, 1.4),
		sized("pack", "[Group] Triage X S01 [BD 1080p]", 40, 9),
		sized("dash", "[Group] Triage X - 05 [1080p]", 30, 1.4),
	)
	for _, hash := range []string{"episode", "pack", "dash"} {
		if !kept(got)[hash] {
			t.Errorf("%s was dropped", hash)
		}
	}
	if !kept(findIn(t, st, 2, 5, sized("four", "Overlord S04E05 1080p WEB-DL-GRP", 50, 1.4)))["four"] {
		t.Error("Overlord IV is no longer season 4")
	}
}

func TestAFirstHalfTakesReleasesWithItsOwnFullName(t *testing.T) {
	st := linkedStore(t, []store.Anime{
		seriesEntry(1, "Blade Net: Alicia", "", "2018-10-01", 24),
		seriesEntry(2, "Blade Net: Alicia - War of Underland", "", "2019-10-01", 12),
		seriesEntry(3, "Blade Net: Alicia - War of Underland Part 2", "", "2020-07-01", 11),
	}, "SEQUEL", "SEQUEL")
	first := sized("first", "[Group] Blade Net - Alicia - War of Underland - 03 [1080p].mkv", 50, 1.4)
	second := sized("second", "[Group] Blade Net - Alicia - War of Underland Part 2 - 03 [1080p].mkv", 90, 1.4)
	before := sized("before", "[Group] Blade Net - Alicia - 03 [1080p].mkv", 90, 1.4)

	got := findIn(t, st, 2, 3, first, second, before)
	if have := kept(got); !have["first"] || have["second"] || have["before"] {
		t.Errorf("the first half kept %v, want only its own episode 3", have)
	}
	if have := kept(findIn(t, st, 3, 3, first, second)); have["first"] || !have["second"] {
		t.Errorf("the second half kept %v, want only Part 2", have)
	}
}

func TestAPackThatStartsAtZeroIsASureCopy(t *testing.T) {
	st := openStore(t)
	if _, err := st.ImportList(context.Background(), []store.Anime{seriesEntry(1, "Quiet Lighthouse", "", "2019-01-01", 12)}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	got := findIn(t, st, 1, 5,
		sized("pack", "[Group] Quiet Lighthouse (00-12) [BD 1080p]", 50, 12),
		sized("open", "[Group] Quiet Lighthouse [BD 1080p] [Batch]", 50, 12),
	)
	if !byHash(t, got, "pack").Confirmed {
		t.Error("a pack that says it holds 0 to 12 is not sure to hold 5")
	}
	if byHash(t, got, "open").Confirmed {
		t.Error("a pack that says nothing about its episodes counts as sure")
	}
	f := NewFinder(st, fixedIndexer{results: []indexer.Torrent{sized("pack", "[Group] Quiet Lighthouse (00-12) [BD 1080p]", 50, 12)}},
		slog.New(slog.NewTextHandler(io.Discard, nil)))
	if have, err := f.EpisodeNumbers(context.Background(), 1); err != nil || len(have) != 12 {
		t.Errorf("episodes known from the pack = %v (%v), want 1 to 12", have, err)
	}
}

type termIndexer map[string][]indexer.Torrent

func (termIndexer) Name() string { return "terms" }
func (m termIndexer) Search(_ context.Context, q indexer.Query) ([]indexer.Torrent, error) {
	return m[q.Text], nil
}

func TestALaterSearchThatKnowsTheSeedersFillsThemIn(t *testing.T) {
	st := openStore(t)
	if _, err := st.ImportList(context.Background(), []store.Anime{seriesEntry(1, "Quiet Lighthouse", "", "2019-01-01", 12)}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	counted := sized("abcdef", "[Group] Quiet Lighthouse - 05 [1080p]", 120, 1.4)
	blind := counted
	blind.Seeders, blind.SeedersKnown = 0, false
	idx := termIndexer{"Quiet Lighthouse 05": {blind}, "Quiet Lighthouse": {counted}}
	f := NewFinder(st, idx, slog.New(slog.NewTextHandler(io.Discard, nil)))
	got, err := f.Find(context.Background(), Request{AnimeID: 1, Episode: 5, Prefs: score.DefaultPreferences()})
	if err != nil {
		t.Fatal(err)
	}
	if len(got.Results) == 0 || !got.Results[0].Torrent.SeedersKnown || got.Results[0].Torrent.Seeders != 120 {
		t.Fatalf("results = %+v, want the known 120 seeders", got.Results)
	}
	if blindNow := idx["Quiet Lighthouse 05"][0]; blindNow.SeedersKnown {
		t.Error("the search's own answer was changed")
	}
}

func TestASecondHalfIsNotTheFirstHalfsEpisode(t *testing.T) {
	st := linkedStore(t, []store.Anime{
		seriesEntry(1, "Blade Net", "", "2012-07-08", 25),
		seriesEntry(2, "Blade Net: Exodus", "", "2018-10-07", 24),
		seriesEntry(3, "Blade Net: Exodus - Under Siege", "", "2019-10-13", 12),
		seriesEntry(4, "Blade Net: Exodus - Under Siege Part 2", "", "2020-07-12", 11),
	}, "SEQUEL", "SEQUEL", "SEQUEL")
	if _, err := st.SaveCorpus(t.Context(), []store.CorpusEntry{{AniListID: 4, Kind: "TV", Episodes: 11,
		Titles: []store.CorpusTitle{{Text: "Blade Net: Exodus - Under Siege 2", Kind: "synonym"}}}}); err != nil {
		t.Fatal(err)
	}
	releases := []indexer.Torrent{
		sized("first", "[Group] Blade Net - Exodus - Under Siege - 03 [1080p].mkv", 50, 1.4),
		sized("second", "[Group] Blade Net - Exodus - Under Siege Part 2 - 03 [1080p].mkv", 40, 1.4),
	}
	for id, want := range map[int]string{3: "first", 4: "second"} {
		got := kept(findIn(t, st, id, 3, releases...))
		if len(got) != 1 || !got[want] {
			t.Errorf("season %d takes %v, want only %s", id, got, want)
		}
	}
}

func TestTheNextSeasonsYearIsNotThisSeason(t *testing.T) {
	year := func(a store.Anime, y int) store.Anime { a.SeasonYear = &y; return a }
	st := linkedStore(t, []store.Anime{
		year(seriesEntry(1, "Iron Oath", "Iron Oath (2016)", "2016-07-01", 12), 2016),
		year(seriesEntry(2, "Iron Oath 2nd Season", "", "2017-04-07", 12), 2017),
	}, "SEQUEL")
	got := findIn(t, st, 1, 5,
		sized("next", "[Group] Iron Oath 2017 - 01~12 [1080p]", 90, 12),
		sized("nextdisc", "[Group] Iron Oath (2017) [BD 1080p]", 90, 12),
		sized("both", "[Group] Iron Oath (2016-2017) S01+S02 [BD 1080p]", 30, 24),
		sized("disc", "[Group] Iron Oath S01 (2017) [BD 1080p]", 30, 12),
		sized("this", "[Group] Iron Oath 2016 - 01~12 [1080p]", 20, 12),
	)
	right := map[string]bool{}
	for _, r := range got.Results {
		right[r.Torrent.InfoHash] = !r.WrongShow
	}
	for hash, want := range map[string]bool{"next": false, "nextdisc": false, "both": true, "disc": true, "this": true} {
		if right[hash] != want {
			t.Errorf("%s taken: %v, want %v", hash, right[hash], want)
		}
	}
}

func TestAFilmsOwnFileIsAsSureAsAFilmPack(t *testing.T) {
	st := linkedStore(t, []store.Anime{
		entryOf(1, "MOVIE", "Quiet/night [Sky's Feel] I. amber petal", "", "2017-10-14", 1, 120),
		entryOf(2, "MOVIE", "Quiet/night [Sky's Feel] II. broken wing", "", "2019-01-12", 1, 117),
	}, "SEQUEL")
	sure := map[string]bool{}
	got := findIn(t, st, 1, 1,
		sized("own", "[Group] Quiet/night Sky's Feel I. Amber Petal (2017) (BD 1080p)", 70, 8),
		sized("pack", "[Group] Quiet/night: Sky's Feel (Complete Movie Pack) [BD1080p]", 13, 20),
		sized("bare", "[Group] Quiet/night Sky's Feel [BD1080p]", 13, 8),
		sized("cinema", "[Group] Quiet/night Sky's Feel I. Amber Petal (2017) (1080p CAM)", 900, 8),
		sized("angle", "Quiet night Sky's Feel I. Amber Petal Movie [HD CAM Corrected Angle]", 900, 8),
	)
	for _, r := range got.Results {
		sure[r.Torrent.InfoHash] = r.Confirmed
	}
	if !sure["own"] || sure["bare"] || sure["cinema"] || sure["angle"] || got.Best == nil || got.Best.Torrent.InfoHash != "own" {
		t.Errorf("sure of %v, best %+v; want the film's own file", sure, got.Best)
	}
}
