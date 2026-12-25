package parse

import (
	"slices"
	"testing"
)

func TestResolutionFromEverySpelling(t *testing.T) {
	for name, want := range map[string]string{
		"[Group] Film (BD 1920x816 HEVC FLAC)":      "1080p",
		"[Group] Film (BD 1920x1036 HEVC FLAC)":     "1080p",
		"[Group] Film (BD 1280x688 HEVC FLAC)":      "720p",
		"[Group] Film (BD 3840x1600 HEVC FLAC)":     "2160p",
		"[Group] Show - 05 (BD 1920x1080p HEVC)":    "1080p",
		"[Group] Show - 05 [1080p60]":               "1080p",
		"[Group] Show - 05 [1080p60fps]":            "1080p",
		"[Group] Show - 05 (1920x1080p60)":          "1080p",
		"[Kawaiika-Raws] Show 05 (BDRip 1920x1080)": "1080p",
		"[Group] Show - 05 (BD 1440x1080)":          "1080p",
		"[Group] Show - 05 (DVD 720x480)":           "480p",
		"[Group] Show - 05 (DVD 720x576)":           "576p",
		"[Group] Show - 05 (640x360)":               "360p",
		"[Group] Show - 05 (1280x720)":              "720p",
		"[Group] Show - 05 (1280x960)":              "960p",
		"[VCB-Studio] Show [05][Ma10p_1080p][x265]": "1080p",
		"[Group] Show - 05 [1080i]":                 "1080p",
		"[Group] Show - 05 [ABCD1080].mkv":          "",
	} {
		if got := Parse(name).Resolution; got != want {
			t.Errorf("%q: resolution %q, want %q", name, got, want)
		}
	}
	for _, name := range []string{"[Group] Show Name 1080p60 HEVC", "[Group] Show Name 1920x1080p HEVC"} {
		if got := Parse(name); got.Title != "Show Name" || got.Episode != 0 {
			t.Errorf("%q: title %q episode %d", name, got.Title, got.Episode)
		}
	}
}

func TestCodecWithADot(t *testing.T) {
	for name, want := range map[string]string{
		"[Group] Show (BD 1920x1080 x.264-10Bit Flac)": "H264",
		"[Group] Show - 05 [1080p x.265]":              "HEVC",
		"[Group] Show - 05 [1080p x265]":               "HEVC",
		"[Group] Show - 05 [1080p H.264]":              "H264",
	} {
		if got := Parse(name).Codec; got != want {
			t.Errorf("%q: codec %q, want %q", name, got, want)
		}
	}
}

func TestPackShapes(t *testing.T) {
	type want struct {
		title                      string
		season, seasonEnd, ep, end int
		batch                      bool
	}
	for name, w := range map[string]want{
		"Show.S02E05.Mission.Complete.1080p.WEB-DL-GRP":                             {"Show", 2, 0, 5, 0, false},
		"[Group] Show S02E05 Mission Complete [1080p]":                              {"Show", 2, 0, 5, 0, false},
		"[Group] Show S02 Complete [1080p]":                                         {"Show", 2, 0, 0, 0, true},
		"[Group] Show S01E01-E12 Complete [1080p]":                                  {"Show", 1, 0, 1, 12, true},
		"[Group] Show S02E05 [1080p][Batch]":                                        {"Show", 2, 0, 5, 0, true},
		"[Erai-raws] Show wo! 3 - 01 ~ 11 [1080p]":                                  {"Show wo! 3", 0, 0, 1, 11, true},
		"[Group] Mob Psycho 100 - 01 ~ 12 [1080p]":                                  {"Mob Psycho 100", 0, 0, 1, 12, true},
		"[Group] Show 3 - 05 [1080p]":                                               {"Show 3", 0, 0, 5, 0, false},
		"[Erai-raws] Bocchi the Rock! - 01 ~ 12 [1080p]":                            {"Bocchi the Rock!", 0, 0, 1, 12, true},
		"[Group] Show (S01+S02+S03) [BD 1080p]":                                     {"Show", 1, 3, 0, 0, true},
		"[Group] Show S1+S2+S3 [BD 1080p]":                                          {"Show", 1, 3, 0, 0, true},
		"[Group] Show Season 1+2+3 [BD 1080p]":                                      {"Show", 1, 3, 0, 0, true},
		"[Group] Show S1-3 [BD 1080p]":                                              {"Show", 1, 3, 0, 0, true},
		"[Group] Show S01-S03 [BD 1080p]":                                           {"Show", 1, 3, 0, 0, true},
		"[Group] Show (01-12+OVA) [BD 1080p]":                                       {"Show", 0, 0, 1, 12, true},
		"[Group] Show 01-12+OVA [1080p]":                                            {"Show", 0, 0, 1, 12, true},
		"[Group] Show 01-12+OVA+SP [1080p]":                                         {"Show", 0, 0, 1, 12, true},
		"[Group] Show (01-12v2) [BD 1080p]":                                         {"Show", 0, 0, 1, 12, true},
		"[Group] Ranma 1-2 (2024) - 05 [1080p]":                                     {"Ranma 1-2", 0, 0, 5, 0, false},
		"[Group] Ranma 1-2 - 05v2 [1080p]":                                          {"Ranma 1-2", 0, 0, 5, 0, false},
		"[Group] Show (01-12) [1080p]":                                              {"Show", 0, 0, 1, 12, true},
		"[Group] Show 1-9 - 2004 [1080p]":                                           {"Show", 0, 0, 1, 9, true},
		"[Group] Show 01-12 [1080p]":                                                {"Show", 0, 0, 1, 12, true},
		"[Group] Kaguya-sama - Ultra Romantic - 01 ~ 13 [1080p][Multiple Subtitle]": {"Kaguya-sama - Ultra Romantic", 0, 0, 1, 13, true},
		"[Trix] Kusuriya no Hitorigoto S02 v2 (COMPLETE) [Dual Audio] (1080p AV1 E-AC3) [Multi Subs] - The Apothecary Diaries Season 2 (VOSTFR) (Batch)": {"Kusuriya no Hitorigoto | The Apothecary Diaries", 2, 0, 0, 0, true},
		"[Trix] Bocchi the Rock! Season 1 [Multi Subs] (BD 1080p AV1) - ぼっち・ざ・ろっく！ (VOSTFR) (Batch)":                                                     {"Bocchi the Rock! | ぼっち・ざ・ろっく！", 1, 0, 0, 0, true},
		"[Good] Show (01-12) [1080p][WEB-DL][English Sub][Batch]":                                                                                        {"Show", 0, 0, 1, 12, true},
		"[Group] Show [1080p] (Batch) Other Name":                                                                                                        {"Show | Other Name", 0, 0, 0, 0, true},
	} {
		r := Parse(name)
		if got := (want{r.Title, r.Season, r.SeasonEnd, r.Episode, r.EpisodeEnd, r.Batch}); got != w {
			t.Errorf("%s\n got  %+v\n want %+v", name, got, w)
		}
	}
}

func TestReadingsKeepRealNames(t *testing.T) {
	names := corpus(t)
	for _, n := range []string{"[No0bSubs] Frieren - Beyond Journey's End S1+S2 01-38 + Specials + Soundtracks (1080p AV1 SUPER MULTI Audio)"} {
		if !slices.Contains(names, n) {
			t.Fatalf("the corpus lost %q", n)
		}
		if r := Parse(n); r.Season != 1 || r.SeasonEnd != 2 || r.Episode != 1 || r.EpisodeEnd != 38 {
			t.Errorf("%q: S%d-%d E%d-%d", n, r.Season, r.SeasonEnd, r.Episode, r.EpisodeEnd)
		}
	}
}
