package match

import "testing"

func TestATitleWrittenAsOneWord(t *testing.T) {
	ix := frierenIndex(t)
	ix.Add(Media{ID: 21355, Format: "TV", Episodes: 25, Year: 2016, Titles: []string{"Re:Zero"}})
	for _, title := range []string{"ReZero", "Re Zero", "Re:Zero", "OnePiece"} {
		want := 21355
		if title == "OnePiece" {
			want = 21
		}
		if got, ok := ix.Match(Query{Title: title}); !ok || got.MediaID != want {
			t.Errorf("%q matched %d (%v), want %d", title, got.MediaID, ok, want)
		}
	}
}

func TestTheYearPicksBetweenTwoShowsOfOneName(t *testing.T) {
	ix := NewIndex()
	ix.Add(Media{ID: 1, Format: "TV", Episodes: 26, Year: 2002, Titles: []string{"Shaman King"}})
	ix.Add(Media{ID: 2, Format: "TV", Episodes: 52, Year: 2021, Titles: []string{"Shaman King"}})
	for year, want := range map[int]int{2002: 1, 2003: 1, 2021: 2, 2020: 2} {
		got, ok := ix.Match(Query{Title: "Shaman King", Year: year})
		if !ok || got.MediaID != want {
			t.Errorf("%d matched %d (%v), want %d", year, got.MediaID, ok, want)
		}
	}
	score := func(year int) float64 { return ix.Rank(Query{Title: "Shaman King", Year: year}, 1)[0].Score }
	if exact, near, none := score(2021), score(2020), score(0); exact <= near || near <= none {
		t.Errorf("exact %.1f, near %.1f, unsaid %.1f: each should be worth less than the last", exact, near, none)
	}
	far := ix.Rank(Query{Title: "Shaman King", Year: 1990}, 1)[0].Score
	if far >= score(0) {
		t.Errorf("a year far off scored %.1f against %.1f with none", far, score(0))
	}
}
