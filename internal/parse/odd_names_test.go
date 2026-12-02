package parse

import "testing"

func TestOddReleaseNames(t *testing.T) {
	for _, c := range []struct {
		name         string
		title, group string
		episode, end int
		batch        bool
	}{
		{"Show Name - Vol.01 [BD 1080p]", "Show Name", "", 0, 0, false},
		{"[Group] Show Name Vol. 2 [BD 1080p]", "Show Name", "Group", 0, 0, false},
		{"[Group] Show Name Vol.2 - 05 [BD 1080p]", "Show Name", "Group", 5, 0, false},
		{"Some Show S01E05 1080p CR WEB-DL AAC2.0 H 264-VARYG (Some Show (2025), Multi-Subs)", "Some Show", "VARYG", 5, 0, false},
		{"Some Show S01E05 1080p AMZN WEB-DL DDP2.0 H 264-Tsundere-Raws (AMZN)", "Some Show", "Tsundere-Raws", 5, 0, false},
		{"[Subs] Long Show 1073.5-1078 (BD 1080p 10-bit)", "Long Show", "Subs", 1074, 1078, true},
		{"[Subs] Long Show 1073-1078.5 (BD 1080p 10-bit)", "Long Show", "Subs", 1073, 1078, true},
		{"[Subs] Long Show 1073-1078 (BD 1080p 10-bit)", "Long Show", "Subs", 1073, 1078, true},
		{"[Discs][2024.01.30][BDMV] Some Show!: The Complete Season", "Some Show!", "Discs", 0, 0, true},
		{"[Group] Show 2023 05 1080p", "Show 2023", "Group", 5, 0, false},
		{"[Group] Show 2023 1080p", "Show 2023", "Group", 0, 0, false},
		{"[Group] Show 2023 - 05 [1080p]", "Show 2023", "Group", 5, 0, false},
		{"[Group] The Show - 05 [1080p]", "The Show", "Group", 5, 0, false},
	} {
		r := Parse(c.name)
		if r.Title != c.title || r.Group != c.group || r.Episode != c.episode || r.EpisodeEnd != c.end || r.Batch != c.batch {
			t.Errorf("%s\n got title %q group %q E%d-%d batch %v\nwant title %q group %q E%d-%d batch %v", c.name,
				r.Title, r.Group, r.Episode, r.EpisodeEnd, r.Batch, c.title, c.group, c.episode, c.end, c.batch)
		}
	}
}
