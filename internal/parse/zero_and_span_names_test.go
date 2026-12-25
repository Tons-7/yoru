package parse

import (
	"slices"
	"testing"
)

func TestAnEpisodeNumberedZeroIsASpecial(t *testing.T) {
	for _, name := range []string{
		"[Group] Fate Stay Night Unlimited Blade Works - 00 [1080p]",
		"[Group] Show S2 - 00 (1080p)",
		"[Group] Show E00 [1080p]",
		"[Group] Show [00][1080p]",
	} {
		if r := Parse(name); !r.Special || r.Batch || r.Episode != 0 {
			t.Errorf("%s: special %v, batch %v, episode %d", name, r.Special, r.Batch, r.Episode)
		}
	}
	for _, name := range []string{
		"[Group] Show - 00-12 [1080p]",
		"[Group] Show S2 [1080p]",
		"[Group] Show - 01 [1080p]",
		"[Group] Mobile Suit Gundam 00 [BD 1080p]",
		"[Group] Mobile Suit Gundam 00 S2 - 05 [BD 1080p]",
	} {
		if r := Parse(name); r.Special {
			t.Errorf("%s was read as a special", name)
		}
	}
}

func TestAHalfEpisodeIsNotTheWholeOne(t *testing.T) {
	for name, special := range map[string]bool{
		"[Judas] Show - S01E12.5 [1080p]": true,
		"Show S01E12.5":                   true,
		"[Judas] Show - S01E12 [1080p]":   false,
		"Show.S01E12.5.Things.1080p.WEB":  false,
		"Show S01E05 5 Centimeters 1080p": false,
	} {
		if got := Parse(name).Special; got != special {
			t.Errorf("%s: special %v, want %v", name, got, special)
		}
	}
}

func TestDualSubsIsNotDualAudio(t *testing.T) {
	for name, want := range map[string]bool{
		"[Group] Show - 05 [1080p][Dual Subs]":       false,
		"[Group] Show - 05 [1080p][Dual-Subtitle]":   false,
		"[Group] Show - 05 [1080p][Dual Audio]":      true,
		"[Group] Show - 05 [1080p][DUAL]":            true,
		"[Group] Show - 05 [Dual Audio][Dual Subs]":  true,
		"[Group] Show - 05 [1080p][Dual][Subtitled]": true,
	} {
		if got := Parse(name).DualAudio; got != want {
			t.Errorf("%s: dual audio %v, want %v", name, got, want)
		}
	}
}

func TestAVolumeRangeIsAPack(t *testing.T) {
	for _, c := range []struct {
		name    string
		episode int
		batch   bool
	}{
		{"[Group] Show Name Vol. 1-6 [BD 1080p]", 0, true},
		{"[Group] Show Name Vol.1 ~ 6 [BD 1080p]", 0, true},
		{"[Group] Show Name Vols. 1-6 [BD 1080p]", 0, true},
		{"[Group] Show Name Vol. 2 - 05 [BD 1080p]", 5, false},
		{"[Group] Show Name Vol. 2 [BD 1080p]", 0, false},
	} {
		if r := Parse(c.name); r.Episode != c.episode || r.Batch != c.batch || r.Title != "Show Name" {
			t.Errorf("%s: episode %d, batch %v, title %q", c.name, r.Episode, r.Batch, r.Title)
		}
	}
}

func TestAPackOfBothPartsNamesNeither(t *testing.T) {
	for _, name := range []string{
		"[Group] Show (Season 1) (Part 1 + Part 2) [BD 1080p]",
		"[Group] Show Part 1+2 [BD 1080p]",
		"[Group] Show Part 1 & 2 [BD 1080p]",
		"[Group] Show Cour 1-2 [BD 1080p]",
	} {
		if r := Parse(name); r.Part != 0 || !r.Batch || r.Episode != 0 || r.Title != "Show" {
			t.Errorf("%s: part %d, batch %v, episode %d, title %q", name, r.Part, r.Batch, r.Episode, r.Title)
		}
	}
	for name, part := range map[string]int{
		"[Group] Show Part 2 [BD 1080p]":    2,
		"[Group] Show Part 2 - 05 [1080p]":  2,
		"[Group] Show S2 Part 2 + OVA [BD]": 2,
	} {
		if got := Parse(name).Part; got != part {
			t.Errorf("%s: part %d, want %d", name, got, part)
		}
	}
}

func TestEnglishAfterAnotherLanguageIsRead(t *testing.T) {
	for name, want := range map[string]bool{
		"[Anitsu] Kusuriya no Hitorigoto S01 [BD 1080p x265 FLAC] [DUAL] [JPN PT-BR] [SUB PT-BR ENG]": true,
		"[Group] Show - 05 (Subs: SPA, ENG)":      true,
		"[Group] Show - 05 [Sub PT-BR | Dub ENG]": false,
		"[Group] Show - 05 [SUB PT-BR]":           false,
	} {
		if got := Parse(name).Subtitles; slices.Contains(got, "en") != want {
			t.Errorf("%s: subtitles %v", name, got)
		}
	}
}
