package score

import (
	"regexp"
	"slices"
	"strings"
	"sync/atomic"

	"yoru/internal/parse"
)

type GroupTier struct {
	Kind  string
	Level int
	Name  string
	match *regexp.Regexp

	byName, remux bool
}

var (
	remuxWord  = regexp.MustCompile(`(?i)\bremux\b`)
	needsRemux = regexp.MustCompile(`(?i)\(\?<?=[^)]*remux`)
	notBefore  = regexp.MustCompile(`(?i)(^|[^a-z0-9])not-$`)
)

func NewGroupTier(kind string, level int, name, pattern string) GroupTier {
	t := GroupTier{Kind: kind, Level: level, Name: name}
	re, err := regexp.Compile("(?i)" + pattern)
	if err != nil {
		t.byName, t.remux = true, needsRemux.MatchString(pattern)
		re = regexp.MustCompile(`(?i)(?:^|[^a-z0-9])(` + regexp.QuoteMeta(name) + `)(?:$|[^a-z0-9-])`)
	}
	t.match = re
	return t
}

func (t GroupTier) names(title string) bool {
	if !t.byName {
		return t.match.MatchString(title)
	}
	if t.remux && !remuxWord.MatchString(title) {
		return false
	}
	return slices.ContainsFunc(t.match.FindAllStringSubmatchIndex(title, -1), func(at []int) bool {
		return !notBefore.MatchString(title[:at[2]])
	})
}

var groupTiers atomic.Pointer[[]GroupTier]

func SetGroupTiers(tiers []GroupTier) { groupTiers.Store(&tiers) }

const (
	groupTierStep = 6.0
	bdTiers       = 8
	webTiers      = 6
	lowQuality    = 50.0
)

func tiersOf(title string, rel parse.Release) (grade *GroupTier, lq bool) {
	tiers := groupTiers.Load()
	if tiers == nil {
		return nil, false
	}
	disc := rel.Source == "BD" || rel.Source == "BDRemux" || rel.Source == "DVD"
	for i := range *tiers {
		t := &(*tiers)[i]
		if !t.names(title) {
			continue
		}
		switch {
		case t.Kind == "lq":
			lq = true
		case t.Kind == "bd" && disc, t.Kind == "web" && !disc:
			if grade == nil || t.Level < grade.Level {
				grade = t
			}
		}
	}
	return grade, lq
}

func lowQualityGroup(c Candidate) bool {
	_, lq := tiersOf(c.Torrent.Title, c.Release)
	return lq
}

func (r *Result) applyTiers(c Candidate) {
	grade, lq := tiersOf(c.Torrent.Title, c.Release)
	if grade != nil {
		top := bdTiers
		if grade.Kind == "web" {
			top = webTiers
		}
		r.Score += float64(top+1-grade.Level) * groupTierStep
		r.addf("%s tier %d group on TRaSH Guides", strings.ToUpper(grade.Kind), grade.Level)
	}
	if lq {
		r.Score -= lowQuality
		r.add("on TRaSH Guides' low-quality group list")
	}
}
