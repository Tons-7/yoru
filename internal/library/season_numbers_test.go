package library

import (
	"context"
	"slices"
	"testing"

	"yoru/internal/metadata"
	"yoru/internal/store"
)

type numberCase struct {
	id, episode int
	title       string
	accepted    bool
	numbers     []int
}

func checkNumbers(t *testing.T, st *store.Store, cases []numberCase) {
	t.Helper()
	for _, c := range cases {
		got := findIn(t, st, c.id, c.episode, release("abcd", c.title, 50))
		if len(got.Results) == 0 {
			if c.accepted {
				t.Errorf("%d episode %d: %s was dropped", c.id, c.episode, c.title)
			}
			continue
		}
		if !c.accepted {
			t.Errorf("%d episode %d took %s", c.id, c.episode, c.title)
			continue
		}
		if r := got.Results[0]; !r.Confirmed || !slices.Equal(r.Numbers, c.numbers) {
			t.Errorf("%d episode %d, %s: confirmed %v numbers %v, want confirmed %v", c.id, c.episode, c.title, r.Confirmed, r.Numbers, c.numbers)
		}
	}
}

func TestASeasonsLateEpisodeIsNotItsFirst(t *testing.T) {
	checkNumbers(t, franchiseStore(t, []store.Anime{
		seriesEntry(1, "Star Harbor", "", "2020-01-01", 12),
		seriesEntry(2, "Star Harbor 2nd Season", "", "2022-01-01", 13),
	}, nil), []numberCase{
		{2, 1, "Star Harbor S02E13 1080p WEB-DL-GRP", false, nil},
		{2, 1, "[Group] Star Harbor S2 - 13 [1080p]", false, nil},
		{2, 1, "[Group] Star Harbor 2nd Season - 13 [1080p]", false, nil},
		{2, 1, "Star Harbor S02E01 1080p WEB-DL-GRP", true, []int{1}},
		{2, 1, "[Group] Star Harbor - 13 [1080p]", true, []int{13}},
		{2, 13, "Star Harbor S02E13 1080p WEB-DL-GRP", true, []int{13, 25}},
		{2, 13, "[Group] Star Harbor S2 - 25 [1080p]", true, []int{13, 25}},
		{2, 1, "[Group] Star Harbor S02 (01-13) [1080p]", true, []int{1, 13}},
		{2, 1, "[Group] Star Harbor S02E13-E14 [1080p]", false, nil},
	})
	checkNumbers(t, franchiseStore(t, []store.Anime{
		seriesEntry(1, "Star Harbor", "", "2020-01-01", 11),
		seriesEntry(2, "Star Harbor 2nd Season", "", "2022-01-01", 13),
	}, nil), []numberCase{
		{2, 1, "Star Harbor S02E12 1080p WEB-DL-GRP", false, nil},
		{2, 2, "Star Harbor S02E13 1080p WEB-DL-GRP", false, nil},
	})
}

func TestASeasonInPartsKeepsTheOtherPartsEpisodesOut(t *testing.T) {
	checkNumbers(t, franchiseStore(t, []store.Anime{
		seriesEntry(1, "Star Harbor", "", "2020-01-01", 12),
		seriesEntry(2, "Star Harbor 2nd Season", "", "2022-01-01", 12),
		seriesEntry(3, "Star Harbor 2nd Season Part 2", "", "2022-07-01", 12),
	}, nil), []numberCase{
		{2, 1, "Star Harbor S02E13 1080p WEB-DL-GRP", false, nil},
		{3, 1, "Star Harbor S02E13 1080p WEB-DL-GRP", true, []int{13, 25}},
		{3, 1, "[Group] Star Harbor 2nd Season Part 2 - 01 [1080p]", true, []int{1, 13, 25}},
	})
}

func TestTheCataloguesSeasonDecidesWhatANumberMeans(t *testing.T) {
	st := franchiseStore(t, []store.Anime{
		seriesEntry(1, "Star Harbor", "", "2020-01-01", 12),
		seriesEntry(2, "Star Harbor 2nd Season", "", "2022-01-01", 13),
	}, nil)
	if _, err := st.SaveEpisodes(context.Background(), 2, []metadata.Episode{
		{Number: 1, TvdbNumber: 13, Absolute: 13, Season: 1},
	}); err != nil {
		t.Fatal(err)
	}
	checkNumbers(t, st, []numberCase{
		{2, 1, "Star Harbor S02E13 1080p WEB-DL-GRP", false, nil},
		{2, 1, "Star Harbor S01E13 1080p WEB-DL-GRP", true, []int{13}},
		{2, 1, "Star Harbor S01E01 1080p WEB-DL-GRP", false, nil},
		{2, 1, "Star Harbor S02E01 1080p WEB-DL-GRP", true, []int{1}},
	})
}

func TestAnUploaderWhoCountsTheWholeShowAsOneSeasonIsUnderstood(t *testing.T) {
	st := franchiseStore(t, []store.Anime{
		seriesEntry(1, "Chibi Godzilla no Gyakushuu", "Chibi Godzilla Raids Again", "2023-04-01", 13),
		seriesEntry(2, "Chibi Godzilla no Gyakushuu 2nd Season", "Chibi Godzilla Raids Again Season 2", "2024-04-01", 52),
		seriesEntry(3, "Chibi Godzilla no Gyakushuu 3rd Season", "Chibi Godzilla Raids Again Season 3", "2025-04-01", 39),
		seriesEntry(4, "Chibi Godzilla no Gyakushuu 4th Season", "Chibi Godzilla Raids Again Season 4", "2026-04-01", 39),
	}, nil)
	const gecko = "[Gecko] Chibi Godzilla Raids Again - S01E112 (ちびゴジラの逆襲; Chibi Godzilla no Gyakushuu 4th Season) [YTB.WEB-DL 1080P]"
	checkNumbers(t, st, []numberCase{
		{4, 8, gecko, true, []int{112}},
		{4, 7, gecko, false, nil},
		{3, 8, gecko, false, nil},
		{4, 8, "[Gecko] Chibi Godzilla Raids Again - S01E08 [1080p]", false, nil},
		{4, 8, "[Gecko] Chibi Godzilla Raids Again - S04E08 [1080p]", true, []int{8, 112}},
		{4, 8, "[Gecko] Chibi Godzilla Raids Again - S03E08 [1080p]", false, nil},
		{4, 8, "[Gecko] Chibi Godzilla Raids Again S01 [1080p]", false, nil},
		{2, 1, "[Gecko] Chibi Godzilla Raids Again - S01E14 [1080p]", false, nil},
	})
}
