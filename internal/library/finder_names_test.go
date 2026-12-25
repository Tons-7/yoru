package library

import (
	"context"
	"fmt"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"

	"yoru/internal/indexer"
	"yoru/internal/parse"
	"yoru/internal/score"
	"yoru/internal/store"
	"yoru/internal/torrent"
)

func packOf(format string, from, to int) []torrent.File {
	var files []torrent.File
	for ep := from; ep <= to; ep++ {
		files = append(files, torrent.File{Name: "Pack/" + fmt.Sprintf(format, ep), Length: 700 << 20})
	}
	return files
}

func pastedFor(t *testing.T, st *store.Store, id, episode int, title string) score.Result {
	t.Helper()
	f := NewFinder(st, fixedIndexer{}, discard())
	f.Ask(id, episode, "", &indexer.Torrent{Title: title, InfoHash: goodHash, Indexer: Pasted})
	got, err := f.Find(context.Background(), Request{AnimeID: id, Episode: episode, Prefs: score.DefaultPreferences()})
	if err != nil || len(got.Results) != 1 {
		t.Fatalf("results = %+v (%v)", got.Results, err)
	}
	return got.Results[0]
}

func TestAPastedLinkFindsItsEpisodeInALaterSeason(t *testing.T) {
	st := franchiseStore(t, []store.Anime{
		seriesEntry(1, "Quiet Harbor", "", "2019-01-01", 12),
		seriesEntry(2, "Quiet Harbor 2nd Season", "", "2021-01-01", 24),
	}, nil)
	r := pastedFor(t, st, 2, 5, "Pasted magnet 1234abcd")
	if slices.Contains(r.Numbers, 5) {
		t.Fatalf("numbers = %v; the name says nothing, so the case is not covered", r.Numbers)
	}
	for name, c := range map[string]struct {
		files []torrent.File
		want  string
	}{
		"season two alone":      {packOf("Quiet Harbor S02E%02d.mkv", 1, 24), "S02E05"},
		"one episode":           {packOf("Quiet Harbor S02E%02d.mkv", 5, 5), "S02E05"},
		"both seasons":          {append(packOf("Quiet Harbor S01E%02d.mkv", 1, 12), packOf("Quiet Harbor S02E%02d.mkv", 1, 24)...), "S02E05"},
		"counted right through": {packOf("Quiet Harbor - %02d.mkv", 1, 36), "- 17"},
		"no season in names":    {packOf("Quiet Harbor - %02d.mkv", 1, 12), "- 05"},
	} {
		if f, _, ok := pickFile(c.files, r); !ok || !strings.Contains(f.Name, c.want) {
			t.Errorf("%s: picked %q (%v), want %s", name, f.Name, ok, c.want)
		}
	}
	if f, _, ok := pickFile(packOf("Quiet Harbor S01E%02d.mkv", 1, 12), r); ok {
		t.Errorf("took %q from the first season", f.Name)
	}

	parts := yozakuraStore(t)
	r = pastedFor(t, parts, yozakura2Part2, 5, "Pasted magnet 1234abcd")
	if f, _, ok := pickFile(packOf("Mission Yozakura Family S02E%02d.mkv", 1, 22), r); !ok || !strings.Contains(f.Name, "S02E17") {
		t.Errorf("second part: picked %q (%v), want S02E17", f.Name, ok)
	}
}

func TestAFullListOfSearchesKeepsOneWithoutANumber(t *testing.T) {
	named := func(terms []string, want string) {
		t.Helper()
		if len(terms) != maxSearchTerms || !slices.Contains(terms, want) {
			t.Errorf("%d searches %q, want %q among them", len(terms), terms, want)
		}
	}
	split := searchTerms([]string{"Yozakura-san Chi no Daisakusen 2nd Season Part 2"}, "Mission: Yozakura Family Season 2 Part 2", 5, 17, 44, nil, false)
	named(split, "Yozakura-san Chi no Daisakusen 2nd Season")
	dub := searchTerms([]string{"Quiet Harbor 2nd Season"}, "Silent Port Season 2", 5, 0, 17, nil, true)
	named(dub, "Quiet Harbor")
	for _, kept := range []string{"Quiet Harbor 2nd Season 05 dub", "Silent Port Season 2 05 dub", "Quiet Harbor 17", "Silent Port 05"} {
		if !slices.Contains(dub, kept) {
			t.Errorf("%q was dropped from %q", kept, dub)
		}
	}
}

func TestAShowWrittenInShortWordsIsFound(t *testing.T) {
	st := franchiseStore(t, []store.Anime{seriesEntry(1, "Dandadan", "DAN DA DAN", "2024-10-04", 12)}, nil)
	got := findIn(t, st, 1, 5,
		sized("short", "[Group] DAN DA DAN (BD 1080p HEVC)", 50, 12),
		sized("other", "[Group] BAN BA BAN (BD 1080p HEVC)", 50, 12),
	)
	if have := kept(got); !have["short"] || byHash(t, got, "short").WrongShow {
		t.Errorf("kept %v, want the release that spells the name in short words", have)
	}
	if kept(got)["other"] {
		t.Error("another show in short words was taken along")
	}
}

func TestASeasonNumberInEitherNameCounts(t *testing.T) {
	st := chainStore(t, [2]string{"Shizuka na Minato", "Quiet Harbor"}, [2]string{"Shizuka na Minato 2", "Quiet Harbor 2"},
		[2]string{"Shizuka na Minato 3", "Quiet Harbor 3"})
	third := parse.Parse("[Group] Shizuka na Minato 3 - 05 [1080p] | Quiet Harbor")
	if verifies(third, request(t, st, 1, 5)) {
		t.Error("season one takes season three's episode")
	}
	if !verifies(third, request(t, st, 3, 5)) {
		t.Error("season three refuses its own episode")
	}
}

func TestADashBeforeTheSeasonNumberIsRead(t *testing.T) {
	st := chainStore(t, [2]string{"Diamond no Ace", "Ace of the Diamond"}, [2]string{"Diamond no Ace: Act II", "Ace of the Diamond act II"})
	got := findIn(t, st, 2, 5,
		sized("dash", "[Group] Diamond no Ace - Act II - 05 [1080p]", 50, 1.4),
		sized("first", "[Group] Diamond no Ace - 05 [1080p]", 90, 1.4),
	)
	if have := kept(got); !have["dash"] || have["first"] {
		t.Fatalf("kept %v, want Act II alone", have)
	}
	if r := byHash(t, got, "dash"); r.WrongShow || !r.Confirmed {
		t.Errorf("wrong show %v, confirmed %v", r.WrongShow, r.Confirmed)
	}
}

func TestADashedNumberOfAnotherShowIsNotTheSequel(t *testing.T) {
	st := chainStore(t, [2]string{"Sword Art Online", "Sword Art Online"}, [2]string{"Sword Art Online II", "Sword Art Online II"})
	got := findIn(t, st, 2, 5,
		sized("own", "[Group] Sword Art Online II - 05 [1080p]", 20, 1.4),
		sized("spin", "[SubsPlease] Sword Art Online Alternative - Gun Gale Online II - 05 (1080p)", 900, 1.4),
	)
	if got.Best == nil || got.Best.Torrent.InfoHash != "own" {
		t.Errorf("best = %+v, want the show's own episode", got.Best)
	}
	if have := kept(got); have["spin"] {
		t.Error("the spin-off's second season is offered as the show's own")
	}

	st = chainStore(t, [2]string{"Diamond no Ace", "Ace of the Diamond"}, [2]string{"Diamond no Ace 2", "Ace of the Diamond: Second Season"},
		[2]string{"Diamond no Ace: Act II", "Ace of the Diamond act II"})
	got = findIn(t, st, 2, 5, sized("third", "[Group] Diamond no Ace - Act II - 05 [1080p]", 50, 1.4))
	if have := kept(got); have["third"] {
		t.Error("the third series is offered as the second")
	}
}

func TestAPackOfBothSeasonsIsNotTheFirstAlone(t *testing.T) {
	st := chainStore(t, [2]string{"Clannad", "Clannad"}, [2]string{"Clannad: After Story", "Clannad: After Story"})
	req := request(t, st, 2, 5)
	for name, want := range map[string]bool{
		"[Group] Clannad (Season 1+2) [BD 1080p][Dual Audio]": false,
		"[Group] Clannad (Season 1) [BD 1080p][Dual Audio]":   true,
	} {
		if got := namesTheFirst(parse.Parse(name), req); got != want {
			t.Errorf("%s: the first season alone = %v, want %v", name, got, want)
		}
	}
}

func TestASequelNamedByASubtitleLeavesTheFirstSeasonAlone(t *testing.T) {
	st := chainStore(t, [2]string{"Dr. Stone", "Dr. Stone"}, [2]string{"Dr. Stone: Stone Wars", "Dr. Stone: Stone Wars"},
		[2]string{"Dr. Stone: New World", "Dr. Stone: New World"})
	req := request(t, st, 3, 5)
	for name, want := range map[string]bool{
		"[Group] Dr. Stone - 05 [1080p]":              false,
		"Dr. Stone S01E05 1080p WEB-DL-GRP":           false,
		"[Group] Dr. Stone - 31 [1080p]":              true,
		"[Group] Dr. Stone S3 - 05 [1080p]":           true,
		"[Group] Dr. Stone - New World - 05 [1080p]":  true,
		"Dr. Stone New World S01E05 1080p WEB-DL-GRP": true,
	} {
		if got := verifies(parse.Parse(name), req); got != want {
			t.Errorf("%s: taken %v, want %v", name, got, want)
		}
	}
	if confirms(parse.Parse("[Group] Dr. Stone S01 [BD 1080p][Batch]"), req) {
		t.Error("the first season's pack counts as sure to hold the sequel")
	}
	if !verifies(parse.Parse("[Group] Dr. Stone - 05 [1080p]"), request(t, st, 1, 5)) {
		t.Error("the first season refuses its own episode")
	}
}

func TestARemakeSaysSoWithItsSeasonName(t *testing.T) {
	year := func(a store.Anime, y int) store.Anime { a.SeasonYear = &y; return a }
	st := linkedStore(t, []store.Anime{
		year(seriesEntry(1, "Fruits Basket", "Fruits Basket", "2001-07-05", 26), 2001),
		year(seriesEntry(2, "Fruits Basket: 1st Season", "Fruits Basket (2019)", "2019-04-06", 25), 2019),
	}, "ALTERNATIVE")
	releases := []indexer.Torrent{
		sized("remake", "[Group] Fruits Basket 1st Season - 05 [1080p]", 90, 1.4),
		sized("dated", "[Group] Fruits Basket 1st Season (2001) - 05 [480p]", 20, 0.3),
		sized("plain", "[Group] Fruits Basket - 05 [480p]", 20, 0.3),
	}
	for id, want := range map[int]map[string]bool{
		1: {"remake": true, "dated": false, "plain": false},
		2: {"remake": false, "plain": false},
	} {
		got := findIn(t, st, id, 5, releases...)
		for hash, wrong := range want {
			if r := byHash(t, got, hash); r.WrongShow != wrong {
				t.Errorf("show %d, %s: wrong show %v, want %v", id, hash, r.WrongShow, wrong)
			}
		}
	}
}

func TestASeasonPackMakesEveryEpisodeKnown(t *testing.T) {
	entry := seriesEntry(1, "Quiet Harbor", "", "2019-01-01", 12)
	numbers := func(status string, packs ...indexer.Torrent) []int {
		t.Helper()
		entry.Status = &status
		st := franchiseStore(t, []store.Anime{entry}, nil)
		loose := []indexer.Torrent{sized("one", "[Group] Quiet Harbor - 01 [1080p]", 9, 1), sized("two", "[Group] Quiet Harbor - 02 [1080p]", 9, 1)}
		got, err := NewFinder(st, fixedIndexer{results: append(loose, packs...)}, discard()).EpisodeNumbers(context.Background(), 1)
		if err != nil {
			t.Fatal(err)
		}
		return got
	}
	season := sized("season", "[Group] Quiet Harbor S01 [BD 1080p][Batch]", 40, 12)
	if got := numbers("FINISHED", season); len(got) != 12 {
		t.Errorf("a finished show with its season pack knows %v, want 1 to 12", got)
	}
	if got := numbers("RELEASING", season); len(got) != 2 {
		t.Errorf("a show still airing knows %v, want 1 and 2", got)
	}
	if got := numbers("FINISHED", sized("dead", "[Group] Quiet Harbor S01 [BD 1080p][Batch]", 0, 12)); len(got) != 2 {
		t.Errorf("a pack nobody shares gives %v, want 1 and 2", got)
	}
}

type crowdedIndexer struct {
	mu        sync.Mutex
	now, most int
}

func (*crowdedIndexer) Name() string { return "counting" }

func (c *crowdedIndexer) Search(context.Context, indexer.Query) ([]indexer.Torrent, error) {
	c.mu.Lock()
	c.now++
	c.most = max(c.most, c.now)
	c.mu.Unlock()
	time.Sleep(20 * time.Millisecond)
	c.mu.Lock()
	c.now--
	c.mu.Unlock()
	return nil, nil
}

func TestABackgroundSearchLeavesRoomForPlay(t *testing.T) {
	st := yozakuraStore(t)
	for background, most := range map[bool]int{true: backgroundConcurrency, false: searchConcurrency} {
		source := &crowdedIndexer{}
		_, err := NewFinder(st, source, discard()).Find(context.Background(),
			Request{AnimeID: yozakura2Part2, Episode: 5, Background: background, Prefs: score.DefaultPreferences()})
		if err != nil {
			t.Fatal(err)
		}
		if source.most > most || !background && source.most < 2 {
			t.Errorf("background %v had %d searches going at once, want %d", background, source.most, most)
		}
	}
	source := &crowdedIndexer{}
	w := &Watcher{finder: NewFinder(st, source, discard())}
	if _, err := w.search(context.Background(), yozakura2Part2, 5, score.DefaultPreferences(), nil); err != nil || source.most > backgroundConcurrency {
		t.Errorf("the new episode check had %d searches going at once (%v)", source.most, err)
	}
}
