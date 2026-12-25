package library

import (
	"context"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"time"

	"yoru/internal/parse"
)

var statedYear = regexp.MustCompile(
	`[\[(]((?:19|20)\d{2})(?:\s*[-~–]\s*((?:19|20)\d{2}))?[\])]|\b((?:19|20)\d{2})[\s._-]+S\d{1,2}(?:E\d|\b)`)

func yearsStated(name string) (from, to int) {
	m := statedYear.FindStringSubmatch(name)
	if m == nil {
		return 0, 0
	}
	from, _ = strconv.Atoi(m[1] + m[3])
	if to, _ = strconv.Atoi(m[2]); to < from {
		to = from
	}
	return from, to
}

type airedYears struct {
	years []int
	later []int
	names string

	remakes []string
	own     int
}

var saysFirstSeason = regexp.MustCompile(`\b(?:1st season|season 1)\b`)

func plainWords(name string) string {
	return strings.TrimSpace(wordSplit.ReplaceAllString(strings.ToLower(name), " "))
}

func (f *Finder) airedIn(ctx context.Context, req Request, titles []string) airedYears {
	if req.Apart {
		return airedYears{}
	}
	franchise, err := f.franchiseOf(ctx, req.AnimeID)
	if err != nil {
		return airedYears{}
	}
	out := airedYears{names: strings.Join(titles, "\n")}
	own := 0
	for _, s := range franchise.Seasons {
		if s.ID == req.AnimeID && s.Year != nil {
			own = *s.Year
		}
	}
	for _, s := range franchise.Seasons {
		if s.Year != nil && *s.Year > 0 {
			out.years = append(out.years, *s.Year)
			if own > 0 && *s.Year > own && series(s.Format) {
				out.later = append(out.later, *s.Year)
			}
		} else if s.ID == req.AnimeID {
			return airedYears{}
		}
	}
	out.own = own
	if own > 0 && !slices.ContainsFunc(titles, func(t string) bool { return saysFirstSeason.MatchString(plainWords(t)) }) {
		related, _ := f.store.Related(ctx, req.AnimeID)
		for _, r := range related {
			if r.Kind != "ALTERNATIVE" || r.Year == nil || *r.Year <= own || !series(r.Format) {
				continue
			}
			names, _ := f.store.SearchTitles(ctx, r.ID)
			for _, name := range names {
				name = plainWords(name)
				show := plainWords(saysFirstSeason.ReplaceAllString(name, " "))
				if show != name && slices.ContainsFunc(titles, func(t string) bool { return plainWords(t) == show }) {
					out.remakes = append(out.remakes, name)
				}
			}
		}
	}
	return out
}

func (a airedYears) uploadedBefore(at time.Time) bool {
	return a.own > 0 && !at.IsZero() && at.Before(time.Date(a.own-1, time.November, 1, 0, 0, 0, 0, time.UTC))
}

var closingYear = regexp.MustCompile(`\s[\[(]?((?:19|20)\d{2})[\])]?$`)

func (a airedYears) contradicts(name string, rel parse.Release) bool {
	if m := closingYear.FindStringSubmatch(strings.TrimSpace(rel.Title)); m != nil && rel.Season == 0 && !strings.Contains(a.names, m[1]) {
		if y, _ := strconv.Atoi(m[1]); slices.Contains(a.later, y) {
			return true
		}
	}
	from, to := yearsStated(name)
	if from == 0 && len(a.remakes) > 0 {
		words := " " + plainWords(name) + " "
		if rel.Season > 0 || slices.ContainsFunc(a.remakes, func(remake string) bool { return strings.Contains(words, " "+remake+" ") }) {
			return true
		}
	}
	if rel.Season == 0 && from == to && slices.Contains(a.later, from) && !strings.Contains(a.names, strconv.Itoa(from)) {
		return true
	}
	if from == 0 || len(a.years) == 0 || strings.Contains(a.names, strconv.Itoa(from)) {
		return false
	}
	for _, y := range a.years {
		if y >= from-1 && y <= to+1 {
			return false
		}
	}
	return true
}
