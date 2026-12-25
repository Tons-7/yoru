package library

import (
	"context"
	"testing"

	"yoru/internal/store"
	"yoru/internal/torrent"
)

func alsoCalled(t *testing.T, st *store.Store, id int, name string) {
	t.Helper()
	if _, err := st.SaveCorpus(context.Background(), []store.CorpusEntry{{AniListID: id, Titles: []store.CorpusTitle{{Text: name, Kind: "synonym"}}}}); err != nil {
		t.Fatal(err)
	}
}

func fits(t *testing.T, st *store.Store, id, episode int, want bool, names ...string) {
	t.Helper()
	for _, name := range names {
		got := findIn(t, st, id, episode, sized("it", name, 90, 2))
		if (got.Best != nil) != want {
			t.Errorf("episode %d of %d: %q picked %v, want %v", episode, id, name, got.Best != nil, want)
		}
	}
}

func TestALongShowDoesNotTakeAnotherSeasonsEpisode(t *testing.T) {
	st := linkedStore(t, []store.Anime{
		aired(seriesEntry(1, "NARUTO", "Naruto", "2002-10-03", 220), 2002, "TV"),
		aired(seriesEntry(2, "NARUTO: Shippuuden", "Naruto: Shippuden", "2007-02-15", 500), 2007, "TV"),
	}, "SEQUEL")
	counted(t, st, 2, 32, 1, 0, 220)
	fits(t, st, 2, 3, false,
		"Naruto Shippuden S05E03 1080p WEB-DL x264-GRP",
		"[Group] Naruto Shippuden - S11E03 [1080p]",
		"Naruto Shippuden S05 1080p BluRay")
	fits(t, st, 2, 3, true, "[Group] Naruto Shippuden - 003 [1080p]")
}

func TestARomanNumeralIsTheShowsOwn(t *testing.T) {
	st := linkedStore(t, []store.Anime{
		aired(seriesEntry(1, "Sword Art Online", "Sword Art Online", "2012-07-08", 25), 2012, "TV"),
		aired(seriesEntry(2, "Sword Art Online II", "Sword Art Online II", "2014-07-05", 24), 2014, "TV"),
		aired(seriesEntry(3, "Sword Art Online: Alicization", "Sword Art Online: Alicization", "2018-10-07", 24), 2018, "TV"),
		aired(seriesEntry(4, "Sword Art Online: Alicization - War of Underworld", "", "2019-10-13", 12), 2019, "TV"),
		aired(seriesEntry(5, "Sword Art Online: Alicization - War of Underworld 2nd Season", "", "2020-07-12", 11), 2020, "TV"),
	}, "SEQUEL", "SEQUEL", "SEQUEL", "SEQUEL")
	fits(t, st, 2, 3, false,
		"[SubsPlease] Sword Art Online - 03 (1080p)",
		"[SubsPlease] Sword Art Online - Alicization - 03 (1080p)")
	fits(t, st, 2, 3, true, "[Group] Sword Art Online II - 03 [1080p]", "[Group] Sword Art Online S02E03 [1080p]")
}

func TestAPackOfSeasonsPlaysOnlyTheSeasonItStates(t *testing.T) {
	st := linkedStore(t, []store.Anime{
		aired(seriesEntry(1, "Mob Psycho 100", "Mob Psycho 100", "2016-07-12", 12), 2016, "TV"),
		aired(seriesEntry(2, "Mob Psycho 100 II", "Mob Psycho 100 II", "2019-01-07", 13), 2019, "TV"),
		aired(seriesEntry(3, "Mob Psycho 100 III", "Mob Psycho 100 III", "2022-10-06", 12), 2022, "TV"),
	}, "SEQUEL", "SEQUEL")
	counted(t, st, 2, 13, 2, 0, 12)
	got := findIn(t, st, 2, 5, sized("pack", "[Group] Mob Psycho 100 (Season 1-3) [BD 1080p][Dual Audio] (Batch)", 90, 40))
	if len(got.Results) != 1 {
		t.Fatalf("%d results", len(got.Results))
	}
	files := func(names ...string) (out []torrent.File) {
		for _, name := range names {
			out = append(out, torrent.File{Name: name, Length: 1 << 30})
		}
		return out
	}
	for want, pack := range map[int][]torrent.File{
		-1: files("Pack/Mob Psycho 100 - 05.mkv", "Pack/Mob Psycho 100 II - 05.mkv", "Pack/Mob Psycho 100 III - 05.mkv"),
		1:  files("Pack/Season 1/05.mkv", "Pack/Season 2/05.mkv", "Pack/Season 3/05.mkv"),
		2:  files("Pack/Mob Psycho 100 S01E05.mkv", "Pack/Mob Psycho 100 S01E06.mkv", "Pack/Mob Psycho 100 S02E05.mkv"),
	} {
		if _, at, _ := pickFile(pack, got.Results[0]); at != want {
			t.Errorf("%s: file %d, want %d", pack[0].Name, at, want)
		}
	}
}

func TestARemakeWithItsOwnNameLeavesTheOriginalAlone(t *testing.T) {
	st := linkedStore(t, []store.Anime{
		aired(seriesEntry(1, "Star Harbor", "Star Harbor", "1992-03-07", 46), 1992, "TV"),
		aired(seriesEntry(2, "Star Harbor Crystal: 1st Season", "", "2014-07-05", 26), 2014, "TV"),
	}, "ALTERNATIVE")
	fits(t, st, 1, 3, true, "Star Harbor S01E03 1080p BluRay")
}

func TestANumeralAfterTheColonMustMatchTheCount(t *testing.T) {
	st := linkedStore(t, []store.Anime{
		aired(seriesEntry(1, "Diamond no Ace", "", "2013-10-06", 75), 2013, "TV"),
		aired(seriesEntry(2, "Diamond no Ace: Second Season", "", "2015-04-06", 51), 2015, "TV"),
		aired(seriesEntry(3, "Diamond no Ace: act II", "", "2019-04-02", 52), 2019, "TV"),
	}, "SEQUEL", "SEQUEL")
	fits(t, st, 3, 3, false, "[Group] Diamond no Ace S02E03 [1080p]")
	fits(t, st, 3, 3, true, "[Group] Diamond no Ace S03E03 [1080p]")
}
