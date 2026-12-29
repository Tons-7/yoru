package library

import (
	"cmp"
	"context"
	"maps"
	"regexp"
	"slices"
	"strings"
	"time"

	"yoru/internal/film"
	"yoru/internal/parse"
	"yoru/internal/score"
	"yoru/internal/store"
	"yoru/internal/torrent"
)

type filmSeries struct {
	key       film.Key
	names     []string
	colliders *showIdentity
}

const seriesMemoTTL = time.Minute

func (f *Finder) rememberSeries(animeID int, s *filmSeries) {
	f.seriesMu.Lock()
	defer f.seriesMu.Unlock()
	if f.seriesSeen == nil {
		f.seriesSeen = map[int]seriesMemo{}
	}
	f.seriesSeen[animeID] = seriesMemo{series: s, at: time.Now()}
}

func (f *Finder) knownSeries(ctx context.Context, animeID int) *filmSeries {
	f.seriesMu.Lock()
	m, ok := f.seriesSeen[animeID]
	f.seriesMu.Unlock()
	if ok && time.Since(m.at) < seriesMemoTTL {
		return m.series
	}
	s := f.filmSeries(ctx, animeID)
	f.rememberSeries(animeID, s)
	return s
}

func (f *Finder) anotherFilm(ctx context.Context, animeID, episode int, names ...string) bool {
	if f == nil || episode > 1 {
		return false
	}
	s := f.knownSeries(ctx, animeID)
	if s == nil {
		return false
	}
	judged := false
	for _, name := range names {
		if strings.TrimSpace(name) == "" {
			continue
		}
		judged = true
		if s.named(name) && s.key.Match(name) != film.Other {
			return false
		}
	}
	return judged
}

func (s *filmSeries) named(title string) bool {
	return s.colliders == nil || !s.colliders.matches(parse.Parse(title), title)
}

func sideStory(format *string) bool {
	if format == nil {
		return false
	}
	switch strings.ToUpper(*format) {
	case "OVA", "SPECIAL":
		return true
	}
	return false
}

func (s *filmSeries) queries() []string {
	if s == nil {
		return nil
	}
	return s.names
}

func single(format *string, episodes *int) bool {
	if format == nil || (episodes != nil && *episodes > 1) {
		return false
	}
	switch strings.ToUpper(*format) {
	case "MOVIE", "OVA", "SPECIAL":
		return true
	case "ONA":
		return episodes != nil
	}
	return false
}

func (f *Finder) filmSeries(ctx context.Context, animeID int) *filmSeries {
	members := f.seriesMembers(ctx, animeID)

	var own *store.Season
	for i := range members {
		if members[i].ID == animeID {
			own = &members[i]
		}
	}
	if own == nil || !single(own.Format, own.Episodes) {
		return nil
	}

	titlesOf := func(s store.Season) []string {
		titles, _ := f.store.SearchTitles(ctx, s.ID)
		titles = append(titles, s.Romaji)
		if s.English != nil {
			titles = append(titles, *s.English)
		}
		return titles
	}

	bases := seriesBases(own.Romaji)
	var romaji, english []string
	chosen := -1
	for i, base := range bases {
		if romaji, english = filmsSharing(members, base); len(romaji) >= 2 {
			chosen = i
			break
		}
	}
	if chosen < 0 {
		return nil
	}
	everyone := chosen == 0 && (len(bases) == 1 || withoutNumeral(bases[1]) != bases[0])
	var siblings []film.Entry
	var colliding []string
	for _, m := range members {
		shares := slices.Contains(seriesBases(m.Romaji), bases[chosen])
		if chosen > 0 && !shares && slices.Contains(seriesBases(m.Romaji), bases[0]) && !single(m.Format, m.Episodes) {
			colliding = append(colliding, titlesOf(m)...)
		}
		if m.ID != animeID && (everyone || shares) {
			siblings = append(siblings, film.Entry{Titles: titlesOf(m), Extra: sideStory(m.Format)})
		}
	}

	out := &filmSeries{key: film.New(film.Entry{Titles: titlesOf(*own), Extra: sideStory(own.Format)}, siblings)}
	if len(colliding) > 0 {
		out.colliders = newShowIdentity(colliding)
	}
	for _, name := range []string{commonPrefix(romaji), commonPrefix(english)} {
		if name = cleanQuery(name); len(strings.Fields(name)) >= 2 && mostlyLatin(name) {
			out.names = append(out.names, name)
		}
	}
	return out
}

func (f *Finder) seriesMembers(ctx context.Context, animeID int) []store.Season {
	collect := func(id int) (chain int, out []store.Season) {
		franchise, err := f.store.Franchise(ctx, id)
		if err != nil {
			return 0, nil
		}
		out = append(out, franchise.Seasons...)
		if related, err := f.store.Related(ctx, id); err == nil {
			for _, r := range related {
				out = append(out, r.Season)
			}
		}
		return len(franchise.Seasons), out
	}

	chain, members := collect(animeID)
	if chain <= 1 {
		for _, m := range members {
			if m.ID == animeID {
				continue
			}
			if longer, theirs := collect(m.ID); longer > 1 {
				members = theirs
				break
			}
		}
	}

	seen := map[int]bool{}
	return slices.DeleteFunc(members, func(m store.Season) bool {
		dup := seen[m.ID]
		seen[m.ID] = true
		return dup
	})
}

func filmsSharing(members []store.Season, base string) (romaji, english []string) {
	for _, m := range members {
		if !slices.Contains(seriesBases(m.Romaji), base) {
			continue
		}
		if !single(m.Format, m.Episodes) {
			return nil, nil
		}
		romaji = append(romaji, m.Romaji)
		if m.English != nil {
			english = append(english, *m.English)
		}
	}
	return romaji, english
}

var seriesSeparator = regexp.MustCompile(`:|\s[-–—]\s`)

func seriesBases(title string) []string {
	var out []string
	for _, at := range seriesSeparator.FindAllStringIndex(title, -1) {
		base := strings.ToLower(strings.TrimSpace(title[:at[0]]))
		if bare := withoutNumeral(base); bare != "" && !slices.Contains(out, bare) {
			out = append(out, bare)
		}
		if base != "" {
			out = append(out, base)
		}
	}
	if len(out) == 0 {
		if whole := strings.ToLower(strings.TrimSpace(title)); whole != "" {
			out = append(out, whole)
		}
	}
	return out
}

var trailingRoman = regexp.MustCompile(`\s+(?:i{1,3}|iv|vi{0,3}|ix|x)$`)

func withoutNumeral(base string) string {
	if trimmed := trailingRoman.ReplaceAllString(base, ""); trimmed != base {
		return trimmed
	}
	return ""
}

var trailingMarker = regexp.MustCompile(`(?i)[\s:,-]+(?:chapter|movie|film|part|vol(?:ume)?|the)?\s*\d*\s*$`)

func commonPrefix(titles []string) string {
	if len(titles) < 2 {
		return ""
	}
	prefix := strings.Fields(titles[0])
	for _, t := range titles[1:] {
		words := strings.Fields(t)
		n := 0
		for n < len(prefix) && n < len(words) && strings.EqualFold(prefix[n], words[n]) {
			n++
		}
		prefix = prefix[:n]
	}
	out := strings.Join(prefix, " ")
	for {
		trimmed := trailingMarker.ReplaceAllString(out, "")
		if trimmed == out {
			return strings.TrimSpace(out)
		}
		out = trimmed
	}
}

var specialFile = regexp.MustCompile(`(?i)\bS\d{1,2}SP\d{1,3}\b|\bSP\s?\d{1,3}\b|\bspecials?\b|\bOVA\b|\bOAD\b`)

func pickSpecial(files []torrent.File) (torrent.File, int, bool) {
	found := -1
	for i, f := range files {
		if !parse.IsVideo(f.Name) || !specialFile.MatchString(parse.BaseName(f.Name)) {
			continue
		}
		if found >= 0 {
			return torrent.File{}, -1, false
		}
		found = i
	}
	if found < 0 {
		return torrent.File{}, -1, false
	}
	return files[found], found, true
}

func (f *Finder) onlySpecial(ctx context.Context, animeID int) bool {
	seasons := 0
	for _, m := range f.seriesMembers(ctx, animeID) {
		switch {
		case m.ID == animeID:
		case sideStory(m.Format):
			return false
		case series(m.Format):
			seasons++
		}
	}
	return seasons == 1
}

func namesItself(name string, own [][]string) bool {
	return namesAny(name, slices.DeleteFunc(slices.Clone(own), func(words []string) bool {
		return !slices.ContainsFunc(words, func(w string) bool { return !slices.Contains(notAnEpisode, w) })
	}))
}

func automaticFile(files []torrent.File, r score.Result) (torrent.File, int, error) {
	if r.FileLimit <= 0 {
		f, i, ok := pickFile(files, r)
		if !ok {
			return f, i, errNotInside
		}
		return f, i, nil
	}
	_, numbered := torrent.Videos(files)
	var lengths []int64
	for i := range numbered {
		lengths = append(lengths, files[i].Length)
	}
	var episode int64
	if slices.Sort(lengths); len(lengths) > 0 {
		episode = lengths[len(lengths)/2]
	}
	if r.RuntimeMinutes > 0 && r.RuntimeMinutes < 24 {
		episode = episode * int64(r.RuntimeMinutes) / 24
	}
	var named, marked []int
	for i, f := range files {
		name := parse.BaseName(f.Name)
		if !parse.IsVideo(f.Name) || f.Length < episode/3 {
			continue
		}
		says := specialFile.MatchString(name) || parse.Parse(name).Special
		if namesItself(name, r.Own) && (says || numbered[i] == 0) {
			named = append(named, i)
		}
		if says {
			marked = append(marked, i)
		}
	}
	at := -1
	switch {
	case len(named) == 1:
		at = named[0]
	case len(named) == 0 && len(marked) == 1 && r.OnlySpecial:
		at = marked[0]
	default:
		return torrent.File{}, -1, errNotInside
	}
	if files[at].Length > r.FileLimit {
		return torrent.File{}, -1, errTooLarge
	}
	return files[at], at, nil
}

var wholeSeries = regexp.MustCompile(
	`(?i)\ball[\s._-]*movies?\b|\bfull[\s._-]*series\b|\bcomplete\b|\bcollection\b|\btrilogy\b|\bbox\b|\bI\s*[-~]\s*(?:I{2,3}|IV|V)\b|\bmovies?\s*\d+\s*[-~]\s*\d+|\[\d{1,2}\s*[-~]\s*\d{1,2}\]|全集`)

var movieFile = regexp.MustCompile(`(?i)\b(?:movies?|films?|gekijou?-?ban)\b|劇場版`)

func saysFilm(path string) bool {
	path = strings.ReplaceAll(path, `\`, "/")
	if movieFile.MatchString(parse.BaseName(path)) {
		return true
	}
	dirs := strings.Split(path, "/")
	return len(dirs) > 2 && movieFile.MatchString(dirs[len(dirs)-2])
}

func pickOnePart(files []torrent.File, r score.Result) (i int, ok, settled bool) {
	plain, numbered := torrent.Videos(files)
	if len(plain)+len(numbered) < 2 {
		return -1, false, false
	}
	var longest int64
	for i, f := range files {
		if slices.Contains(plain, i) || numbered[i] > 0 {
			longest = max(longest, f.Length)
		}
	}
	var named, marked, both []int
	marks := 0
	for i, f := range files {
		if !parse.IsVideo(f.Name) || r.Movie && (f.Length < longest/4 || !slices.Contains(plain, i) && numbered[i] == 0) {
			continue
		}
		mine := namesAny(parse.BaseName(f.Name), r.Own)
		says := !r.Movie && specialFile.MatchString(parse.BaseName(f.Name)) || r.Movie && saysFilm(f.Name)
		if mine {
			named = append(named, i)
		}
		if says {
			marked = append(marked, i)
			if slices.Contains(plain, i) || numbered[i] > 0 {
				marks++
			}
		}
		if mine && says {
			both = append(both, i)
		}
	}
	for _, set := range [][]int{both, named, marked} {
		if len(set) == 1 {
			return set[0], true, true
		}
	}
	if len(named) > 1 && !slices.ContainsFunc(named, func(i int) bool { return numbered[i] > 0 }) {
		return slices.MaxFunc(named, func(a, b int) int { return cmp.Compare(files[a].Length, files[b].Length) }), true, true
	}
	if marks == len(plain)+len(numbered) && !r.Movie {
		return -1, false, false
	}
	if !r.Release.Batch && len(numbered) < 3 {
		numbers := map[int]bool{}
		for _, i := range marked {
			if n, _ := film.Number(parse.BaseName(files[i].Name)); n > 0 {
				numbers[n] = true
			}
		}
		return -1, false, len(numbers) > 1
	}
	if r.Movie {
		plain = slices.DeleteFunc(plain, func(i int) bool { return specialFile.MatchString(parse.BaseName(files[i].Name)) })
	}
	if len(plain) == 1 && !slices.ContainsFunc(slices.Collect(maps.Keys(numbered)), func(i int) bool {
		return files[i].Length > files[plain[0]].Length*2
	}) {
		return plain[0], true, true
	}
	return -1, false, true
}

func pickFile(files []torrent.File, r score.Result) (torrent.File, int, bool) {
	if r.Film == nil {
		if r.OnePart {
			if i, ok, settled := pickOnePart(files, r); ok {
				return files[i], i, true
			} else if settled {
				return torrent.File{}, -1, false
			}
		}
		if r.TotalEpisodes == 1 && r.Release.Batch && !r.Movie {
			if f, i, ok := pickSpecial(files); ok {
				return f, i, true
			}
		}
		scope := torrent.Scope{Season: r.Season, Counted: r.Counted, Others: r.Others, Named: r.Named, Listed: r.Listed}
		own, at, held := torrent.File{}, -1, false
		if r.OwnCount && r.Episode > 0 && !slices.Contains(r.Numbers, r.Episode) {
			own, at, held = torrent.PickInPack(files, r.Episode, []int{r.Episode}, scope)
			inFolder := r.SeasonStated && torrent.PathSeason(own.Name) == r.Season
			if held && r.Season > 1 && (inFolder || parse.Parse(parse.BaseName(own.Name)).Season == r.Season) {
				return own, at, true
			}
			held = held && !r.SeasonStated
		}
		if f, i, ok := torrent.PickInPack(files, r.Episode, r.Numbers, scope); ok {
			return f, i, true
		}
		if held {
			return own, at, true
		}
		if (r.TotalEpisodes == 1 || r.OnePart) && !r.Release.Batch {
			return torrent.PickVideo(files)
		}
		return torrent.File{}, -1, false
	}
	named := make([]film.File, len(files))
	for i, f := range files {
		named[i] = film.File{Name: f.Name, Length: f.Length}
	}
	if i, ok := r.Film.Pick(named); ok {
		return files[i], i, true
	}
	videos := 0
	for _, f := range named {
		if parse.IsVideo(f.Name) {
			videos++
		}
	}
	if !r.Release.Batch && videos > 1 {
		return torrent.PickVideo(files)
	}
	return torrent.File{}, -1, false
}
