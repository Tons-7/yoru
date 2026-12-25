package library

import (
	"context"
	"testing"
	"time"

	"yoru/internal/indexer"
	"yoru/internal/metadata"
	"yoru/internal/store"
)

func aired(a store.Anime, year int, format string) store.Anime {
	a.SeasonYear, a.Format = &year, &format
	return a
}

func counted(t *testing.T, st *store.Store, id, episodes, season, tvdb, absolute int) {
	t.Helper()
	var eps []metadata.Episode
	for n := 1; n <= episodes; n++ {
		eps = append(eps, metadata.Episode{Number: n, Season: season, TvdbNumber: tvdb + n, Absolute: absolute + n})
	}
	if _, err := st.SaveEpisodes(context.Background(), id, eps); err != nil {
		t.Fatal(err)
	}
}

func bestIs(t *testing.T, st *store.Store, id, episode int, want string, results ...indexer.Torrent) {
	t.Helper()
	got := findIn(t, st, id, episode, results...)
	picked := ""
	if got.Best != nil {
		picked = got.Best.Torrent.InfoHash
	}
	if picked != want {
		t.Errorf("episode %d of %d: picked %q, want %q", episode, id, picked, want)
	}
}

func TestAFilmIsNotAnEpisodeOfTheSeason(t *testing.T) {
	st := linkedStore(t, []store.Anime{
		aired(seriesEntry(1, "Jujutsu Kaisen", "JUJUTSU KAISEN", "2020-10-03", 24), 2020, "TV"),
		aired(seriesEntry(2, "Jujutsu Kaisen 0", "JUJUTSU KAISEN 0", "2021-12-24", 1), 2021, "MOVIE"),
		aired(seriesEntry(3, "Jujutsu Kaisen 2nd Season", "JUJUTSU KAISEN Season 2", "2023-07-06", 23), 2023, "TV"),
	}, "SEQUEL", "SEQUEL")
	counted(t, st, 3, 23, 2, 0, 24)
	film := sized("film", "[Judas] Jujutsu Kaisen - Movie 01 - Jujutsu Kaisen 0 [BD 1080p][HEVC x265 10bit][Dual-Audio][Multi-Subs] (Movie)", 126, 3)
	pack := sized("pack", "[EMBER] Jujutsu Kaisen (2020-2023) (Season 1 + 2 + Movie) [BDRip] [1080p Dual Audio HEVC 10 bits] (Sorcery Fight) (Batch)", 98, 40)
	bestIs(t, st, 3, 8, "pack", film, pack)
	bestIs(t, st, 3, 8, "", film)
	for _, r := range findIn(t, st, 3, 8, pack).Results {
		if !r.OwnCount {
			t.Error("the pack's S02E08 is not looked for")
		}
	}
}

func TestAPartTwoIsNotTheSecondSeason(t *testing.T) {
	st := linkedStore(t, []store.Anime{
		aired(seriesEntry(1, "Mushoku Tensei: Isekai Ittara Honki Dasu", "Mushoku Tensei: Jobless Reincarnation", "2021-01-11", 11), 2021, "TV"),
		func() store.Anime {
			a := aired(seriesEntry(2, "Mushoku Tensei: Isekai Ittara Honki Dasu Part 2", "Mushoku Tensei: Jobless Reincarnation Cour 2", "2021-10-04", 12), 2021, "TV")
			a.Synonyms = `["Mushoku Tensei: Jobless Reincarnation Part 2","เกิดชาตินี้พี่ต้องเทพ พาร์ท 2"]`
			return a
		}(),
		aired(seriesEntry(3, "Mushoku Tensei II: Isekai Ittara Honki Dasu", "Mushoku Tensei: Jobless Reincarnation Season 2", "2023-07-03", 13), 2023, "TV"),
		aired(seriesEntry(4, "Mushoku Tensei II: Isekai Ittara Honki Dasu Part 2", "Mushoku Tensei: Jobless Reincarnation Season 2 Part 2", "2024-04-08", 12), 2024, "TV"),
	}, "SEQUEL", "SEQUEL", "SEQUEL")
	for _, name := range []string{"Mushoku Tensei: Jobless Reincarnation Part 2", "เกิดชาตินี้พี่ต้องเทพ พาร์ท 2"} {
		alsoCalled(t, st, 2, name)
	}
	counted(t, st, 2, 12, 1, 11, 11)
	counted(t, st, 4, 12, 2, 13, 36)
	for _, second := range []string{
		"[Erai-raws] Mushoku Tensei II: Isekai Ittara Honki Dasu Part 2 - 03 [1080p][Multiple Subtitle]",
		"[Erai-raws] Mushoku Tensei II: Isekai Ittara Honki Dasu Part 2 - 01 ~ 12 [1080p][Multiple Subtitle] [BATCH]",
		"[Group] Mushoku Tensei II - 14 [1080p]",
		"[Judas] Mushoku Tensei II: Isekai Ittara Honki Dasu [BD 1080p] (Batch)",
	} {
		bestIs(t, st, 2, 3, "", sized("second", second, 90, 2))
	}
	pack := sized("pack", "[EMBER] Mushoku Tensei: Jobless Reincarnation (2024) (Season 2 | Part 2) [BDRip] [1080p Dual Audio HEVC 10 bits DDP] (Mushoku Tensei II: Isekai Ittara Honki Dasu Part 2) (Batch)", 175, 20)
	single := sized("single", "[Group] Mushoku Tensei: Isekai Ittara Honki Dasu Part 2 - 04 [1080p]", 20, 1)
	bestIs(t, st, 2, 4, "", pack)
	bestIs(t, st, 2, 4, "single", pack, single)
	bestIs(t, st, 4, 4, "pack", pack)
}

func TestAPackOfBothPossibleSeasonsIsLeftAlone(t *testing.T) {
	st := linkedStore(t, []store.Anime{
		aired(seriesEntry(1, "Kimetsu no Yaiba", "Demon Slayer: Kimetsu no Yaiba", "2019-04-06", 26), 2019, "TV"),
		aired(seriesEntry(2, "Kimetsu no Yaiba: Yuukaku-hen", "Demon Slayer: Kimetsu no Yaiba Entertainment District Arc", "2021-12-05", 11), 2021, "TV"),
	}, "SEQUEL")
	counted(t, st, 2, 11, 3, 0, 33)
	every := sized("every", "[Tenrai-Sensei] Demon Slayer: Kimetsu no Yaiba S1+S2+S3 + Movie [BD][1080p][HEVC 10bit x265][Dual Audio]  | Mugen Ressha Hen (Mugen Train Arc - Infinity Train) | Yuukaku-hen (Entertainment District Arc)", 90, 60)
	arc := sized("arc", "[EMBER] Demon Slayer (2021) (Season 2 Part 02) [BDRip] [1080p Dual Audio HEVC 10 bits] (Kimetsu no Yaiba: Yuukaku-hen | Demon Slayer: Entertainment District Arc) (Batch)", 19, 15)
	bestIs(t, st, 2, 5, "arc", every, arc)
}

func TestALaterPartTakesOnlyItsOwnSeason(t *testing.T) {
	st := linkedStore(t, []store.Anime{
		aired(seriesEntry(1, "Re:Zero kara Hajimeru Isekai Seikatsu", "Re:ZERO -Starting Life in Another World-", "2016-04-04", 25), 2016, "TV"),
		aired(seriesEntry(2, "Re:Zero kara Hajimeru Isekai Seikatsu 2nd Season", "Re:ZERO -Starting Life in Another World- Season 2", "2020-07-08", 13), 2020, "TV"),
		aired(seriesEntry(3, "Re:Zero kara Hajimeru Isekai Seikatsu 2nd Season Part 2", "Re:ZERO -Starting Life in Another World- Season 2 Part 2", "2021-01-06", 12), 2021, "TV"),
	}, "SEQUEL", "SEQUEL")
	counted(t, st, 3, 12, 2, 13, 38)
	bestIs(t, st, 3, 3, "part",
		sized("third", "Re ZERO Starting Life in Another World S03E16 1080p CR WEB-DL DUAL AAC2.0 H 264-VARYG (Re:Zero kara Hajimeru Isekai Seikatsu 2nd Season Part 2, Dual-Audio, Multi-Subs)", 55, 1.4),
		sized("part", "[Erai-raws] Re.Zero kara Hajimeru Isekai Seikatsu 2nd Season Part 2 - 01 ~ 12 [1080p][HEVC][BATCH][Multiple Subtitle] [ENG][POR-BR][SPA-LA][SPA][ARA][FRE][GER][ITA][RUS]", 22, 10))
}

func TestASequelNamedOnlyByItsSubtitleIsFound(t *testing.T) {
	st := linkedStore(t, []store.Anime{
		aired(seriesEntry(1, "Tougen Anki", "TOUGEN ANKI", "2025-07-11", 24), 2025, "TV"),
		aired(seriesEntry(2, "Tougen Anki: Nikko・Kegon no Taki-hen", "", "2026-10-02", 12), 2026, "TV"),
	}, "SEQUEL")
	bestIs(t, st, 2, 5, "own",
		sized("own", "[Erai-raws] Tougen Anki: Nikko Kegon no Taki-hen - 05 [1080p CR WEB-DL AVC AAC][MultiSub][D0EDD13F]", 86, 1.4),
		sized("first", "[Erai-raws] Tougen Anki - 05 [1080p CR WEB-DL AVC AAC][MultiSub][D0EDD13E]", 200, 1.4))
}

func TestASeasonNumberCountedDifferentlyIsStillTheShow(t *testing.T) {
	st := linkedStore(t, []store.Anime{
		aired(seriesEntry(1, "Tokyo Revengers", "Tokyo Revengers", "2021-04-11", 24), 2021, "TV"),
		aired(seriesEntry(2, "Tokyo Revengers: Seiya Kessen-hen", "Tokyo Revengers: Christmas Showdown", "2023-01-08", 13), 2023, "TV"),
		aired(seriesEntry(3, "Tokyo Revengers: Tenjiku-hen", "Tokyo Revengers: Tenjiku Arc", "2023-10-04", 13), 2023, "TV"),
		aired(seriesEntry(4, "Tokyo Revengers: Santen Sensou-hen", "", "2026-10-02", 13), 2026, "TV"),
	}, "SEQUEL", "SEQUEL", "SEQUEL")
	bestIs(t, st, 4, 12, "own",
		sized("own", "[DKB] Tokyo Revengers: Santen Sensou-hen - S05E12 [1080p][HEVC x265 10bit][Dual-Audio][Multi-Subs][weekly]", 48, 0.7),
		sized("other", "[DKB] Tokyo Revengers - S03E12 [1080p][HEVC x265 10bit][Dual-Audio][Multi-Subs][weekly]", 300, 0.7))
}

func TestANumberAfterTheSubtitleIsTheSeason(t *testing.T) {
	st := linkedStore(t, []store.Anime{
		aired(seriesEntry(1, "Cyberpunk: Edgerunners", "Cyberpunk: Edgerunners", "2022-09-13", 10), 2022, "ONA"),
		aired(seriesEntry(2, "Cyberpunk: Edgerunners 2", "Cyberpunk: Edgerunners 2", "2026-10-20", 10), 2026, "ONA"),
	}, "SEQUEL")
	bestIs(t, st, 2, 10, "second",
		sized("first", "[Anime Time] Cyberpunk Edgerunners (Season 1) [BD] [Dual Audio][1080p][HEVC 10bit x265][OPUS][Multi-Sub] [Batch] Hepburn: Saibāpanku Edjirannāzu", 430, 8),
		sized("second", "[Erai-raws] Cyberpunk: Edgerunners 2 - 01 ~ 10 [1080p NF WEB-DL HEVC EAC3][MultiSub] [BATCH]", 193, 8))
}

func TestAPackThatCountsItsOwnEpisodesIsNotReadByTheWholeRun(t *testing.T) {
	st := linkedStore(t, []store.Anime{
		aired(seriesEntry(1, "NARUTO", "Naruto", "2002-10-03", 220), 2002, "TV"),
		aired(seriesEntry(2, "NARUTO: Shippuuden", "Naruto: Shippuden", "2007-02-15", 500), 2007, "TV"),
	}, "SEQUEL")
	bestIs(t, st, 2, 5, "whole",
		sized("late", "[Erai-raws] Naruto Shippuuden - 080 ~ 500 [1080p CR WEB-DL AVC AAC][MultiSub] [BATCH]", 66, 500),
		sized("whole", "Naruto Shippuuden (Complete Series 001-500) [1080p] [h264] [x265] [HorribleSubs] [AnimeRG]", 14, 300))
}

func TestASeasonNumberMeansTheRemake(t *testing.T) {
	st := linkedStore(t, []store.Anime{
		aired(seriesEntry(1, "Fruits Basket", "Fruits Basket", "2001-07-05", 26), 2001, "TV"),
		aired(seriesEntry(2, "Fruits Basket: 1st Season", "Fruits Basket (2019)", "2019-04-06", 25), 2019, "TV"),
	}, "ALTERNATIVE")
	remake := sized("remake", "Fruits.Basket.S01.v2.1080p.Blu-Ray.10-Bit.Dual-Audio.TrueHD.x265-iAHD", 15, 40)
	bestIs(t, st, 1, 5, "old", remake, sized("old", "Fruits Basket (2001) 1080p BluRay HEVC AAC 5.1", 19, 20))
	bestIs(t, st, 2, 5, "remake", remake)
}

func TestAReleaseFromLongBeforeTheShowIsNotIt(t *testing.T) {
	st := linkedStore(t, []store.Anime{aired(seriesEntry(1, "Quiet Harbor", "", "2026-10-02", 12), 2026, "TV")})
	early := sized("early", "[Group] Quiet Harbor [1080p][Batch]", 90, 12)
	early.Published = time.Date(2025, time.October, 20, 0, 0, 0, 0, time.UTC)
	bestIs(t, st, 1, 5, "", early)
	early.Published = time.Date(2025, time.December, 20, 0, 0, 0, 0, time.UTC)
	bestIs(t, st, 1, 5, "early", early)
}
