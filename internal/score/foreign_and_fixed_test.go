package score

import (
	"slices"
	"testing"

	"yoru/internal/parse"
)

func TestADualAudioForeignDubIsNotAnEnglishDub(t *testing.T) {
	for name, reject := range map[string]bool{
		"Show S01E05 1080p Dual Audio [Hindi Dub]":                 true,
		"Show S01E05 1080p Dual Audio [Hindi Dub] [English Subs]":  true,
		"[Group] Show - 05 [Multi Audio][Hindi Dub + English]":     false,
		"[Group] Show - 05 [Dual Audio][English Dub][Spanish Dub]": false,
		"[Group] Show - 05 [Dual Audio]":                           false,
	} {
		if got := audioMismatch(parse.Parse(name), "dub"); got != reject {
			t.Errorf("%s: refused %v, want %v", name, got, reject)
		}
	}
	if audioMismatch(parse.Parse("Show S01E05 1080p Dual Audio [Hindi Dub]"), "sub") {
		t.Error("a dual audio release with Japanese sound was refused to a sub watcher")
	}
}

func TestAFixOfAnotherFilmDoesNotOutdateTheRightOne(t *testing.T) {
	right := seeded("[Group] Film I [1080p]", 1<<30, 30)
	other := seeded("[Group] Film II [1080p][v2]", 1<<30, 30)
	other.WrongFilm = true
	show := seeded("[Group] Else [1080p][v2]", 1<<30, 30)
	show.WrongShow = true
	for _, r := range Rank([]Candidate{right, other, show}, DefaultPreferences()) {
		if r.Torrent.Title == right.Torrent.Title && r.outdated != 0 {
			t.Errorf("the right film counts as outdated %d times", r.outdated)
		}
	}
}

func TestAFixInAnotherFormatIsNotAFix(t *testing.T) {
	for _, c := range []struct {
		held, fix string
		want      bool
	}{
		{"[G] Show - 05 [1080p][H.264]", "[G] Show - 05v2 [1080p][HEVC]", false},
		{"[G] Show - 05 [1080p][WEB-DL]", "[G] Show - 05v2 [1080p][BD]", false},
		{"[G] Show - 05 [1080p][HEVC]", "[G] Show - 05v2 [1080p][HEVC]", true},
		{"[G] Show - 05 [1080p]", "[G] Show - 05v2 [1080p][WEB-DL][HEVC]", true},
	} {
		if got := Fixes(Result{Candidate: candidate(c.fix, 10, 1<<30)}, parse.Parse(c.held)); got != c.want {
			t.Errorf("%s fixes %s: %v, want %v", c.fix, c.held, got, c.want)
		}
	}
}

func TestAReleaseNobodyCanReadIsNotIdeal(t *testing.T) {
	prefs := DefaultPreferences()
	foreign := subCandidate("[Group] Show - 05 [1080p][CHS]", 50)
	english := subCandidate("[Good] Show - 05 [1080p][English Sub]", 50)
	plain := subCandidate("[Plain] Show - 05 [1080p]", 50)
	ideal := func(c Candidate) bool { return Ideal(Rank([]Candidate{c}, prefs)[0], prefs) }
	if ideal(foreign) || !ideal(english) || !ideal(plain) {
		t.Errorf("ideal: foreign %v, English %v, unlabelled %v", ideal(foreign), ideal(english), ideal(plain))
	}
	ranked := Rank([]Candidate{foreign, english}, prefs)
	if !Better(ranked[0], foreign.Torrent.InfoHash, foreign.Release, ranked, prefs) {
		t.Error("the English release does not replace the foreign one")
	}
	if !Better(ranked[0], "gone", foreign.Release, ranked, prefs) {
		t.Error("the English release does not replace a foreign one that is no longer listed")
	}
}

func TestAReadableTenBitBeatsAForeignOnlyRelease(t *testing.T) {
	prefs := DefaultPreferences()
	hi10 := subCandidate("[Old] Show - 05 [1080p Hi10P][English Sub]", 20)
	foreign := subCandidate("[Group] Show - 05 [1080p][CHS]", 20)
	if top := Rank([]Candidate{foreign, hi10}, prefs)[0]; top.Torrent.Title != hi10.Torrent.Title {
		t.Errorf("picked %s", top.Torrent.Title)
	}
	unreadable := subCandidate("[Old] Show - 05 [1080p Hi10P][CHS]", 200)
	for _, r := range Rank([]Candidate{foreign, unreadable}, prefs) {
		if r.Torrent.Title == unreadable.Torrent.Title && r.AutoPick {
			t.Error("a 10-bit release with foreign subtitles was lifted too")
		}
	}
}

func TestAnOldVersionBeatsAForeignOnlyRelease(t *testing.T) {
	prefs := DefaultPreferences()
	v1 := subCandidate("[Group] Show - 05 [1080p][English Sub]", 40)
	italian := subCandidate("[Other] Show - 05 [1080p][Ita Sub]", 40)
	for _, seeders := range []int{0, 40} {
		v2 := subCandidate("[Group] Show - 05v2 [1080p][English Sub]", seeders)
		ranked := Rank([]Candidate{italian, v1, v2}, prefs)
		foreign := slices.IndexFunc(ranked, func(r Result) bool { return r.Torrent.Title == italian.Torrent.Title })
		first := slices.IndexFunc(ranked, func(r Result) bool { return r.Torrent.Title == v1.Torrent.Title })
		if first > foreign {
			t.Errorf("with %d seeders on the fix, the Italian release comes before the English first version", seeders)
		}
		if seeders > 0 && ranked[0].Torrent.Title != v2.Torrent.Title {
			t.Errorf("the fix no longer comes first: %s", ranked[0].Torrent.Title)
		}
	}
}
