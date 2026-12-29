package torrent

import (
	"cmp"
	"maps"
	"path"
	"slices"
	"strings"

	"yoru/internal/parse"
)

type Place struct {
	Season int
	Number int
}

type placed struct {
	Place
	last int
}

func (p placed) holds(want Place) bool {
	return p.Season == want.Season && p.Number <= want.Number && want.Number <= p.last
}

func placedFiles(files []File, numbered map[int]int, others []string, beside bool) map[int]placed {
	root := sharedFolder(files)
	out := map[int]placed{}
	for i, n := range numbered {
		name := strings.ReplaceAll(files[i].Name, `\`, "/")
		if namesOther(strings.TrimPrefix(name, root), others) {
			continue
		}
		from := name
		if beside {
			from = path.Join(path.Base(path.Dir(name)), path.Base(name))
		}
		season := PathSeason(from)
		if season <= 0 {
			continue
		}
		last := n
		if r := parse.Parse(path.Base(name)); r.Episode == n && r.EpisodeEnd > n {
			last = r.EpisodeEnd
		}
		out[i] = placed{Place{season, n}, last}
	}
	return out
}

func lastNumbers(places map[int]placed) map[int]int {
	out := map[int]int{}
	for _, p := range places {
		out[p.Season] = max(out[p.Season], p.last)
	}
	return out
}

func sameSeasons(pack, listed map[int]int, wanted int) bool {
	if len(pack) == 0 || len(listed) < 2 {
		return false
	}
	newest, final := slices.Max(slices.Collect(maps.Keys(listed))), slices.Max(slices.Collect(maps.Keys(pack)))
	equal := false
	for season, last := range pack {
		length, ok := listed[season]
		switch {
		case !ok, last > length && season != newest:
			return false
		case last < length && season <= wanted && season != final:
			return false
		case last == length && season <= wanted:
			equal = true
		}
	}
	return equal
}

func listedElsewhere(at placed, episode int, listed map[int]Place) bool {
	for other, place := range listed {
		if other != episode && at.holds(place) && !at.holds(listed[episode]) {
			return true
		}
	}
	return false
}

func titlesDisagree(titled map[int]int, places map[int]placed, listed map[int]Place) bool {
	agree, disagree := 0, 0
	for i, episode := range titled {
		at, ok := places[i]
		want, known := listed[episode]
		switch {
		case !ok || !known:
		case at.holds(want):
			agree++
		default:
			disagree++
		}
	}
	return disagree > agree
}

func swapped(titled map[int]int, places map[int]placed, episode, other int, listed map[int]Place) bool {
	for i, named := range titled {
		p, ok := places[i]
		if !ok {
			continue
		}
		if named == episode && !p.holds(listed[episode]) || named != other && p.holds(listed[other]) {
			return true
		}
	}
	return false
}

func largestTogether(files []File, found []int) (int, bool) {
	if len(found) == 0 || len(found) > 1 && !sameFolder(files, found) {
		return 0, false
	}
	return slices.MaxFunc(found, func(a, b int) int { return cmp.Compare(files[a].Length, files[b].Length) }), true
}

func listedFile(files []File, videos []int, numbered map[int]int, episode int, scope Scope) (int, bool) {
	place, ok := scope.Listed[episode]
	if !ok || place.Season <= 0 || place.Number <= 0 {
		return 0, false
	}
	places := placedFiles(files, numbered, scope.Others, false)
	var found []int
	for _, i := range videos {
		if p, ok := places[i]; ok && p.holds(place) {
			found = append(found, i)
		}
	}
	if len(found) == 0 {
		return 0, false
	}
	listed := map[int]int{}
	for _, p := range scope.Listed {
		listed[p.Season] = max(listed[p.Season], p.Number)
	}
	titled := namedEpisodes(files, videos, scope.Named)
	if !sameSeasons(lastNumbers(places), listed, place.Season) || titlesDisagree(titled, places, scope.Listed) {
		return 0, false
	}
	for _, i := range found {
		other, ok := titled[i]
		at, known := scope.Listed[other]
		if ok && known && other != episode && !places[i].holds(at) && swapped(titled, places, episode, other, scope.Listed) {
			return 0, false
		}
	}
	return largestTogether(files, found)
}

func numberedByFolder(files []File, videos []int) map[int]int {
	folders := map[string][]int{}
	for _, i := range videos {
		dir := path.Dir(strings.ReplaceAll(files[i].Name, `\`, "/"))
		folders[dir] = append(folders[dir], i)
	}
	out := map[int]int{}
	for _, inside := range folders {
		floor := medianLength(files, inside) / 4
		for _, i := range inside {
			if n := episodeInName(parse.BaseName(files[i].Name)); n > 0 && files[i].Length >= floor {
				out[i] = n
			}
		}
	}
	return out
}

func nameBeforeNumber(name string) string {
	base := path.Base(strings.ReplaceAll(name, `\`, "/"))
	loc := episodeMarker.FindStringIndex(base)
	if loc == nil {
		return ""
	}
	return titleKey(base[:loc[0]])
}

func usualName(files []File, places map[int]placed) string {
	count := map[string]int{}
	for i := range places {
		count[nameBeforeNumber(files[i].Name)]++
	}
	for name, n := range count {
		if name != "" && n*2 > len(places) {
			return name
		}
	}
	return ""
}

func besideSeasons(files []File, videos []int, places map[int]placed, want int, others []string) []int {
	usual, root := usualName(files, places), sharedFolder(files)
	if usual == "" {
		return nil
	}
	smallest := int64(0)
	for i := range places {
		if smallest == 0 || files[i].Length < smallest {
			smallest = files[i].Length
		}
	}
	var found []int
	for _, i := range videos {
		base := parse.BaseName(files[i].Name)
		if _, seasoned := places[i]; seasoned || files[i].Length < smallest/2 {
			continue
		}
		if episodeInName(base) != want || nameBeforeNumber(base) != usual {
			continue
		}
		if !namesOther(strings.TrimPrefix(strings.ReplaceAll(files[i].Name, `\`, "/"), root), others) {
			found = append(found, i)
		}
	}
	return found
}

func countedThrough(files []File, videos []int, episode, want int, scope Scope) (int, bool) {
	if scope.Season > 1 || scope.Counted > 1 || want <= 0 {
		return 0, false
	}
	numbered := numberedByFolder(files, videos)
	places := placedFiles(files, numbered, scope.Others, true)
	first, last := map[int]int{}, lastNumbers(places)
	for _, p := range places {
		if n, ok := first[p.Season]; !ok || p.Number < n {
			first[p.Season] = p.Number
		}
	}
	seasons := slices.Sorted(maps.Keys(last))
	if len(seasons) < 2 {
		return 0, false
	}
	for k := 1; k < len(seasons); k++ {
		if first[seasons[k]] <= last[seasons[k-1]] {
			return 0, false
		}
	}
	var found []int
	for _, i := range videos {
		p, ok := places[i]
		if !ok || want < p.Number || want > p.last {
			continue
		}
		if listedElsewhere(p, episode, scope.Listed) {
			return 0, false
		}
		found = append(found, i)
	}
	if len(found) == 0 && want > first[seasons[0]] && want < last[seasons[len(seasons)-1]] {
		found = besideSeasons(files, videos, places, want, scope.Others)
	}
	return largestTogether(files, found)
}
