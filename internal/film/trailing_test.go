package film

import "testing"

func TestAPlainNumberTellsFilmsApart(t *testing.T) {
	one := Entry{Titles: []string{"Cyborg 009: Call of Justice 1"}}
	two := Entry{Titles: []string{"Cyborg 009: Call of Justice 2"}}
	three := Entry{Titles: []string{"Cyborg 009: Call of Justice 3"}}
	key := New(two, []Entry{one, three})
	for name, want := range map[string]Verdict{
		"[Group] Cyborg 009 Call of Justice 2 [BD 1080p]":   Ours,
		"[Group] Cyborg 009 Call of Justice 1 [BD 1080p]":   Other,
		"[Group] Cyborg 009 Call of Justice 3 [BD 1080p]":   Other,
		"[Group] Cyborg 009 Call of Justice [BD 1080p]":     Unknown,
		"[Group] Cyborg 009 Call of Justice 1-3 [BD 1080p]": Unknown,
	} {
		if got := key.Match(name); got != want {
			t.Errorf("%s = %v, want %v", name, got, want)
		}
	}
	lone := New(Entry{Titles: []string{"Steins Gate 0"}}, []Entry{{Titles: []string{"Another Story"}}})
	if lone.Number != 0 {
		t.Errorf("a number no other film differs in was taken as film %d", lone.Number)
	}
}

func TestQualityTagsAreNotFilmNumbers(t *testing.T) {
	for _, name := range []string{
		"The Garden of Sinners Collection 1080p BluRay 10-bit x265",
		"The Garden of Sinners Collection 1080p BluRay E-AC-3 -Raws",
		"The Garden of Sinners Collection 1080p BluRay TrueHD Atmos 7.1",
		"The Garden of Sinners Collection 1080p BluRay AC3 5.1 8 bit",
	} {
		if n, fractional := Number(name); n != 0 || fractional {
			t.Errorf("%s was read as film %d, fractional %v", name, n, fractional)
		}
	}
	if n, _ := Number("Garden of Sinners 6 1080p 10-bit"); n != 6 {
		t.Errorf("film 6 was read as %d", n)
	}
}
