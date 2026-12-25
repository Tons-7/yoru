package library

import (
	"context"
	"errors"
	"regexp"
	"strings"
	"time"
	"unicode"
	"unicode/utf8"

	"yoru/internal/anilist"
	"yoru/internal/parse"
	"yoru/internal/store"
)

const (
	seasonsLookup = 2 * time.Minute
	partsApart    = 2
)

var (
	seasonsSettle = 500 * time.Millisecond

	errSeasonsUnknown = errors.New("the show's seasons aren't known")

	sequelWord = regexp.MustCompile(`^(season|(the )?final\b|(part|cour|act|stage|second|third|fourth|fifth|[ivx]+)\b)`)
	partTail   = regexp.MustCompile(`[\s:,-]+(part|cour)\s*(\d+|[ivx]+)$`)
	firstTail  = regexp.MustCompile(`[\s:,-]+(\((tv|\d{4})\)|(1st|first) season|season 1)$`)
)

func (r *Relations) Seasons(ctx context.Context, animeID int) (season, total int, err error) {
	franchise, known, err := r.savedSeasons(ctx, animeID)
	if err != nil {
		return 0, 0, err
	}
	if len(franchise.Seasons) == 1 && franchise.Seasons[0].Romaji != "" && !series(franchise.Seasons[0].Format) {
		return 0, 0, nil
	}
	if known {
		if r.store.RelationsStale(ctx, animeID, relationsMaxAge) {
			r.refreshSeasons(ctx, animeID)
			anilist.NoteRefreshing(ctx)
		}
		season, total = showSeasons(franchise, animeID)
		return season, total, nil
	}

	select {
	case <-ctx.Done():
		return 0, 0, ctx.Err()
	case <-time.After(seasonsSettle):
	}
	select {
	case <-ctx.Done():
		return 0, 0, ctx.Err()
	case r.lookup <- struct{}{}:
	}
	done := make(chan error, 1)
	go func() {
		defer func() { <-r.lookup }()
		if _, known, err := r.savedSeasons(ctx, animeID); err == nil && known {
			done <- nil
			return
		}
		done <- r.lookUpSeasons(ctx, animeID)
	}()
	select {
	case <-ctx.Done():
		return 0, 0, ctx.Err()
	case err := <-done:
		if err != nil {
			return 0, 0, err
		}
	}
	franchise, known, err = r.savedSeasons(ctx, animeID)
	if err != nil {
		return 0, 0, err
	}
	if !known {
		return 0, 0, errSeasonsUnknown
	}
	season, total = showSeasons(franchise, animeID)
	return season, total, nil
}

func (r *Relations) refreshSeasons(ctx context.Context, animeID int) {
	select {
	case r.lookup <- struct{}{}:
	default:
		return
	}
	go func() {
		defer func() { <-r.lookup }()
		if err := r.lookUpSeasons(ctx, animeID); err != nil {
			r.log.Warn("refresh seasons", "anime", animeID, "err", err)
		}
	}()
}

func (r *Relations) lookUpSeasons(ctx context.Context, animeID int) error {
	ctx, cancel := context.WithTimeout(anilist.LiveFirst(anilist.Background(context.WithoutCancel(ctx))), seasonsLookup)
	defer cancel()
	ctx, _ = anilist.WithServed(ctx)
	if r.store.RelationsStale(ctx, animeID, relationsMaxAge) {
		if _, err := r.Fetch(ctx, animeID); err != nil {
			return err
		}
	}
	franchise, err := r.store.Franchise(ctx, animeID)
	if err != nil {
		return err
	}
	blank, err := r.unnamed(ctx, animeID, franchise)
	if err != nil || len(blank) == 0 {
		return err
	}
	_, err = NewImporter(r.store, r.al, r.log).Hydrate(ctx, blank)
	return err
}

func (r *Relations) savedSeasons(ctx context.Context, animeID int) (franchise store.Franchise, known bool, err error) {
	franchise, err = r.store.Franchise(ctx, animeID)
	if err != nil {
		return franchise, false, err
	}
	if len(franchise.Seasons) < 2 && !r.store.RelationsFetched(ctx, animeID) {
		return franchise, false, nil
	}
	blank, err := r.unnamed(ctx, animeID, franchise)
	return franchise, err == nil && len(blank) == 0, err
}

func (r *Relations) unnamed(ctx context.Context, animeID int, franchise store.Franchise) ([]int, error) {
	var ids, blank []int
	if len(franchise.Seasons) == 0 {
		ids = append(ids, animeID)
	}
	for _, s := range franchise.Seasons {
		if s.Romaji == "" {
			ids = append(ids, s.ID)
		}
	}
	if len(ids) == 0 {
		return nil, nil
	}
	dead, err := r.store.DeadAnime(ctx, ids)
	if err != nil {
		return nil, err
	}
	for _, id := range ids {
		if !dead[id] {
			blank = append(blank, id)
		}
	}
	return blank, nil
}

func showSeasons(franchise store.Franchise, animeID int) (season, total int) {
	var entries []store.Season
	var show []int
	mine := -1
	for _, s := range franchise.Seasons {
		if s.Romaji == "" || !series(s.Format) {
			continue
		}
		i := len(entries)
		entries, show = append(entries, s), append(show, i)
		for j := range i {
			if show[j] == j && continues(s, entries[j]) {
				show[i] = j
				break
			}
		}
		if s.ID == animeID {
			mine = i
		}
	}
	if mine < 0 {
		return 0, 0
	}

	n, before, others := 0, -1, false
	for i, s := range entries {
		if show[i] != show[mine] {
			others = true
			continue
		}
		if before < 0 || !sameSeason(entries[before], s, before == show[mine]) {
			n++
		}
		before = i
		if named := namedSeason(s); named > 0 && named != n {
			return 0, 0
		}
		if i == mine {
			season = n
		}
		if i == mine || s.Status == nil || (*s.Status != "NOT_YET_RELEASED" && *s.Status != "CANCELLED") {
			total = n
		}
	}
	if total == 1 {
		if _, roman := parse.NumeralSeason(entries[mine].Romaji); roman || others {
			return 0, 0
		}
	}
	return season, total
}

func namedSeason(s store.Season) int {
	for _, t := range seasonTitles(s) {
		if n := parse.SeasonOf(t); n > 0 {
			return n
		}
	}
	return 0
}

func seasonTitles(s store.Season) [2]string {
	titles := [2]string{s.Romaji}
	if s.English != nil {
		titles[1] = *s.English
	}
	for i, t := range titles {
		titles[i] = strings.ToLower(strings.ReplaceAll(strings.TrimSpace(t), "’", "'"))
	}
	return titles
}

func continues(s, first store.Season) bool {
	heads := seasonTitles(first)
	for i, t := range seasonTitles(s) {
		if continuesTitle(t, firstTail.ReplaceAllString(heads[i], "")) {
			return true
		}
	}
	return false
}

func continuesTitle(title, head string) bool {
	rest, ok := strings.CutPrefix(title, head)
	if !ok || head == "" {
		return false
	}
	if rest == "" {
		return true
	}
	next, size := utf8.DecodeRuneInString(rest)
	switch {
	case unicode.IsLetter(next):
		return false
	case next == '\'' || next == '-':
		after, _ := utf8.DecodeRuneInString(rest[size:])
		return !unicode.IsLetter(after)
	case !unicode.IsSpace(next):
		return true
	}
	rest = strings.TrimSpace(rest)
	next, _ = utf8.DecodeRuneInString(rest)
	last, _ := utf8.DecodeLastRuneInString(head)
	return !unicode.IsLetter(next) || (!unicode.IsLetter(last) && !unicode.IsDigit(last)) || sequelWord.MatchString(rest)
}

func sameSeason(before, s store.Season, beforeIsFirst bool) bool {
	if named := namedSeason(s); named > 0 && named == namedSeason(before) {
		return true
	}
	if before.Year != nil && s.Year != nil && *s.Year-*before.Year > partsApart {
		return false
	}
	earlier := seasonTitles(before)
	for i, t := range seasonTitles(s) {
		if t == "" || earlier[i] == "" {
			continue
		}
		if parse.PartOf(t) > 1 {
			if whole := partTail.ReplaceAllString(t, ""); whole != t && whole == partTail.ReplaceAllString(earlier[i], "") {
				return true
			}
			continue
		}
		if whole := beforeDash(t); whole != "" && ((whole == earlier[i] && !beforeIsFirst) || whole == beforeDash(earlier[i])) {
			return true
		}
	}
	return false
}

func beforeDash(title string) string {
	if i := strings.LastIndex(title, " - "); i > 8 {
		return strings.TrimSpace(title[:i])
	}
	return ""
}
