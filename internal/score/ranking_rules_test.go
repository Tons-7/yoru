package score

import (
	"math/rand/v2"
	"slices"
	"testing"
	"time"

	"yoru/internal/film"
	"yoru/internal/parse"
)

func TestPackOfAnAiringShowIsMeasuredPerEpisode(t *testing.T) {
	c := candidate("[G] Show (Batch) [1080p]", 50, 12<<30)
	c.Episode = 12
	if got := c.EpisodeBytes(); got != 1<<30 {
		t.Fatalf("per episode %d, want a twelfth of the pack", got)
	}
	c.TotalEpisodes = 24
	if got := c.EpisodeBytes(); got != 1<<29 {
		t.Fatalf("per episode %d, want the known count used", got)
	}
	single := candidate("[G] Show - 12 [1080p]", 50, 12<<30)
	single.Episode = 12
	if got := single.EpisodeBytes(); got != 12<<30 {
		t.Fatalf("a single episode counted as %d", got)
	}
}

func TestAFreshUploadIsNotDeadBeforeItIsCounted(t *testing.T) {
	prefs := DefaultPreferences()
	fresh := candidate("[G] Show - 05 [1080p]", 0, 1<<30)
	fresh.Torrent.Published = time.Now().Add(-5 * time.Minute)
	if r := Rank([]Candidate{fresh}, prefs)[0]; !r.AutoPick {
		t.Fatalf("five minutes old: %q", r.Blocked)
	}
	for name, published := range map[string]time.Time{"an hour old": time.Now().Add(-time.Hour), "undated": {}} {
		fresh.Torrent.Published = published
		if r := Rank([]Candidate{fresh}, prefs)[0]; r.AutoPick {
			t.Errorf("%s with no seeders is picked", name)
		}
	}
}

func TestRankingDoesNotDependOnTheOrderGiven(t *testing.T) {
	var cands []Candidate
	for _, c := range []struct {
		title   string
		seeders int
	}{
		{"[A] Show - 05 [1080p].mkv", 70}, {"[A] Show - 05v2 [1080p].mkv", 60}, {"[A] Show - 05v3 [1080p].mkv", 20},
		{"[B] Show - 05 [1080p].mkv", 25}, {"[C] Show - 05 [1080p][HEVC].mkv", 11}, {"[D] Show - 05 [720p].mkv", 90},
	} {
		cands = append(cands, candidate(c.title, c.seeders, 1<<30))
	}
	cands[4].Film = &film.Key{Count: 3}
	prefs := DefaultPreferences()
	order := func(in []Candidate) []string {
		var out []string
		for _, r := range Rank(in, prefs) {
			out = append(out, r.Torrent.Title)
		}
		return out
	}
	want := order(cands)
	for range 200 {
		rand.Shuffle(len(cands), func(i, j int) { cands[i], cands[j] = cands[j], cands[i] })
		if got := order(cands); !slices.Equal(got, want) {
			t.Fatalf("ranked %v from one order and %v from another", want, got)
		}
	}
	at := func(title string) int { return slices.Index(want, title) }
	if v3, v2, v1 := at("[A] Show - 05v3 [1080p].mkv"), at("[A] Show - 05v2 [1080p].mkv"), at("[A] Show - 05 [1080p].mkv"); v3 > v2 || v2 > v1 {
		t.Fatalf("versions out of order: %v", want)
	}
}

func TestUnknownTierWordsAreNotAResolution(t *testing.T) {
	for in, want := range map[string]Tier{
		"1080p:BDRip":    {Resolution: "1080p"},
		"2160p:HEVC":     {Resolution: "2160p", Codec: "HEVC"},
		"nonsense":       {},
		"1080i:TV":       {Resolution: "1080i", Source: "TV"},
		"720p:something": {Resolution: "720p"},
	} {
		if got := ParseTier(in); got != want {
			t.Errorf("%q = %+v, want %+v", in, got, want)
		}
	}
}

func TestWantedSaysWhatIsWaitedFor(t *testing.T) {
	for _, c := range []struct {
		ladder, groups []string
		want           string
	}{
		{nil, nil, "a release"},
		{[]string{"1080p:WEB", "720p"}, nil, "a 1080p release"},
		{nil, []string{"One", "Two"}, "One or Two"},
		{[]string{"720p"}, []string{"One"}, "One at 720p"},
	} {
		var prefs Preferences
		for _, l := range c.ladder {
			prefs.Ladder = append(prefs.Ladder, ParseTier(l))
		}
		prefs.PreferGroups = c.groups
		if got := Wanted(prefs); got != c.want {
			t.Errorf("%v %v = %q, want %q", c.ladder, c.groups, got, c.want)
		}
	}
}

func TestATierPatternGoCannotReadFallsBackToTheName(t *testing.T) {
	tier := NewGroupTier("web", 1, "Some Group", `(?<=\[)SomeGroup(?=\])`)
	SetGroupTiers([]GroupTier{tier})
	t.Cleanup(func() { SetGroupTiers(nil) })
	for title, want := range map[string]bool{
		"[some group] Show - 05 [WEB 1080p]":    true,
		"[Awesome Group] Show - 05 [WEB 1080p]": false,
		"[Some Groups] Show - 05 [WEB 1080p]":   false,
	} {
		if grade, _ := tiersOf(title, parse.Parse(title)); (grade != nil) != want {
			t.Errorf("%s graded %v, want %v", title, grade != nil, want)
		}
	}
}
