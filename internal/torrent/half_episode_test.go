package torrent

import "testing"

func TestAHalfEpisodeFileIsNotTheWholeEpisode(t *testing.T) {
	for name, want := range map[string]int{
		"[Judas] Show - S01E12.5 [1080p].mkv": 0,
		"Show S01E12.5.mkv":                   0,
		"[Judas] Show - S01E12 [1080p].mkv":   12,
		"Show S01E12.mkv":                     12,
		"Show.S01E12.5.Things.1080p.WEB.mkv":  12,
	} {
		if got := episodeInName(name); got != want {
			t.Errorf("%s: episode %d, want %d", name, got, want)
		}
	}
}
