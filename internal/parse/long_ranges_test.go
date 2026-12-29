package parse

import "testing"

func TestABareEpisodeRangeIsNotPartOfTheName(t *testing.T) {
	for name, want := range map[string]Release{
		"Detective Conan 0124-0452 [1080p WEB-DL] [Bilibili.tv] [Official English Subtitles]": {Title: "Detective Conan", Episode: 124, EpisodeEnd: 452},
		"Detective Conan 124-452 [1080p WEB-DL]":                                              {Title: "Detective Conan", Episode: 124, EpisodeEnd: 452},
		"Detective Conan 170-171 [M-L]":                                                       {Title: "Detective Conan", Group: "M-L", Episode: 170, EpisodeEnd: 171},
		"[YZS SoftSubs] Detective Conan 0166-0167-0168 [Remastered 720p]":                     {Title: "Detective Conan", Group: "YZS SoftSubs", Episode: 166, EpisodeEnd: 168},
		"[Baaro] Detective Conan 172-173 [ENG-SUB]":                                           {Title: "Detective Conan", Group: "Baaro", Episode: 172, EpisodeEnd: 173},
		"[PsyPlex] Detective Conan 1-1006 + Movies 1-23 Batch":                                {Title: "Detective Conan", Group: "PsyPlex", Episode: 1, EpisodeEnd: 1006},
	} {
		got := Parse(name)
		if got.Title != want.Title || got.Group != want.Group || got.Episode != want.Episode || got.EpisodeEnd != want.EpisodeEnd || !got.Batch {
			t.Errorf("Parse(%q) = title %q, group %q, %d-%d, batch %v", name, got.Title, got.Group, got.Episode, got.EpisodeEnd, got.Batch)
		}
	}
	for name, group := range map[string]string{
		"Show.S01E05.1080p.WEB-DL.x264-VARYG": "VARYG",
		"Show - 05 [1080p]-770":               "770",
	} {
		if got := Parse(name).Group; got != group {
			t.Errorf("Parse(%q).Group = %q, want %q", name, got, group)
		}
	}
}

func TestAnEpisodeRangeWithoutAGroupInFront(t *testing.T) {
	for name, want := range map[string]Release{
		"Detective Conan 0166-0167-0168 [Remastered 720p]":   {Title: "Detective Conan", Episode: 166, EpisodeEnd: 168},
		"Detective Conan 0166-0167-0168":                     {Title: "Detective Conan", Episode: 166, EpisodeEnd: 168},
		"Detective.Conan.0124-0452":                          {Title: "Detective Conan", Episode: 124, EpisodeEnd: 452},
		"Detective.Conan.0124-0452.1080p.WEB-DL.H.264-VARYG": {Title: "Detective Conan", Group: "VARYG", Episode: 124, EpisodeEnd: 452},
		"Detective.Conan.0166-0167-0168.720p.mkv":            {Title: "Detective Conan", Episode: 166, EpisodeEnd: 168},
	} {
		got := Parse(name)
		if got.Title != want.Title || got.Group != want.Group || got.Episode != want.Episode || got.EpisodeEnd != want.EpisodeEnd || !got.Batch {
			t.Errorf("Parse(%q) = title %q, group %q, %d-%d, batch %v", name, got.Title, got.Group, got.Episode, got.EpisodeEnd, got.Batch)
		}
	}
}

func TestNumbersThatAreNotARangeStayInTheName(t *testing.T) {
	for name, want := range map[string]Release{
		"86 01-11 [1080p]":                 {Title: "86", Episode: 1, EpisodeEnd: 11},
		"22-7 [1080p]":                     {Title: "22-7"},
		"22-7 (2020) - 05 [1080p]":         {Title: "22-7", Episode: 5},
		"Mob Psycho 100 01-12 [1080p]":     {Title: "Mob Psycho 100", Episode: 1, EpisodeEnd: 12},
		"Mob Psycho 100 S01-S02 [1080p]":   {Title: "Mob Psycho 100", Group: "S02"},
		"Area 88 01-12":                    {Title: "Area 88", Episode: 1, EpisodeEnd: 12},
		"07-Ghost 01-25 [BD]":              {Title: "07-Ghost", Episode: 1, EpisodeEnd: 25},
		"Show 2011-2013 [BD]":              {Title: "Show 2011-2013"},
		"Show 2012-11-12 720p":             {Title: "Show 2012-11-12"},
		"Show 1920-1080 [BD]":              {Title: "Show 1920-1080"},
		"Show.2011-2013.1080p.x264-GRP":    {Title: "Show 2011-2013", Group: "GRP"},
		"Show.S01E05.AAC2.0.H.264-VARYG":   {Title: "Show", Group: "VARYG", Episode: 5},
		"[G] Show 100-101-102-103 [1080p]": {Title: "Show", Group: "G", Episode: 100, EpisodeEnd: 103},
	} {
		got := Parse(name)
		if got.Title != want.Title || got.Group != want.Group || got.Episode != want.Episode || got.EpisodeEnd != want.EpisodeEnd {
			t.Errorf("Parse(%q) = title %q, group %q, %d-%d", name, got.Title, got.Group, got.Episode, got.EpisodeEnd)
		}
	}
}
