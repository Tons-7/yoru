package torrent

import (
	"bufio"
	"fmt"
	"maps"
	"os"
	"slices"
	"strconv"
	"strings"
	"testing"

	"yoru/internal/parse"
)

func lines(t *testing.T, name string, fields int) [][]string {
	t.Helper()
	f, err := os.Open("testdata/" + name)
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	var out [][]string
	for in := bufio.NewScanner(f); in.Scan(); {
		out = append(out, strings.SplitN(in.Text(), "\t", fields))
	}
	return out
}

func realPack(t *testing.T, name string) []File {
	t.Helper()
	var files []File
	for _, l := range lines(t, name, 2) {
		length, _ := strconv.ParseInt(l[0], 10, 64)
		files = append(files, File{Name: l[1], Length: length})
	}
	return files
}

func conanScope(t *testing.T) Scope {
	t.Helper()
	scope := Scope{Season: 1, Others: []string{"movie", "movies", "ova", "ovas", "special", "specials"},
		Named: map[int][]string{}, Listed: map[int]Place{}}
	for _, l := range lines(t, "conan_listing.txt", 4) {
		n, _ := strconv.Atoi(l[0])
		season, _ := strconv.Atoi(l[1])
		number, _ := strconv.Atoi(l[2])
		if l[3] != "" {
			scope.Named[n] = []string{l[3]}
		}
		if season > 0 && number > 0 {
			scope.Listed[n] = Place{season, number}
		}
	}
	return scope
}

func TestALongShowsPackNumberedBySeasonGivesTheRightEpisode(t *testing.T) {
	files, scope := realPack(t, "conan_by_season.txt"), conanScope(t)
	want := map[Place]string{}
	for _, f := range files {
		if r := parse.Parse(parse.BaseName(f.Name)); parse.IsVideo(f.Name) && r.Season > 0 {
			for n := r.Episode; n <= max(r.Episode, r.EpisodeEnd); n++ {
				want[Place{r.Season, n}] = f.Name
			}
		}
	}
	checked := []int{1, 40, 165, 168, 170, 171, 172, 173, 176, 177, 178, 185, 348, 349, 222, 224, 664, 1200}
	if os.Getenv("YORU_EVERY_EPISODE") != "" {
		checked = slices.Sorted(maps.Keys(scope.Listed))
	}
	for group := range slices.Chunk(checked, max(1, len(checked)/12)) {
		t.Run(fmt.Sprintf("from %d", group[0]), func(t *testing.T) {
			t.Parallel()
			for _, ep := range group {
				f, _, ok := PickInPack(files, ep, []int{ep}, scope)
				if held := want[scope.Listed[ep]]; ok != (held != "") || f.Name != held {
					t.Errorf("episode %d picked %q, want %q", ep, f.Name, held)
				}
			}
		})
	}
}

func TestALongShowsPackNumberedStraightThrough(t *testing.T) {
	files, scope := realPack(t, "conan_by_number.txt"), conanScope(t)
	for _, ep := range []int{168, 170, 171, 172, 173, 176, 177, 178, 185} {
		f, _, ok := PickInPack(files, ep, []int{ep}, scope)
		if want := fmt.Sprintf(" - %04d ", ep); !ok || !strings.Contains(f.Name, want) {
			t.Errorf("episode %d picked %q (%v)", ep, f.Name, ok)
		}
	}
}

func TestSeasonFoldersCountedStraightThroughGiveTheEpisodesNumber(t *testing.T) {
	files, scope := realPack(t, "conan_mixed.txt"), conanScope(t)
	checked := []int{1, 5, 12, 24, 100, 101, 168, 170, 176, 185, 761, 762, 1000, 1001}
	if os.Getenv("YORU_EVERY_EPISODE") != "" {
		checked = slices.Sorted(maps.Keys(scope.Listed))
	}
	for _, ep := range checked {
		want := fmt.Sprintf("Detective Conan - %04d.mkv", ep)
		held := false
		for _, f := range files {
			held = held || strings.HasSuffix(f.Name, want)
		}
		f, _, ok := PickInPack(files, ep, []int{ep}, scope)
		if ok != held || ok && !strings.HasSuffix(f.Name, want) {
			t.Errorf("episode %d picked %q (%v), in the pack %v", ep, f.Name, ok, held)
		}
	}
}

func TestAPackSplitIntoOtherSeasonsIsNotGuessed(t *testing.T) {
	listed := map[int]Place{}
	for ep := 1; ep <= 50; ep++ {
		listed[ep] = Place{(ep-1)/25 + 1, (ep-1)%25 + 1}
	}
	split := func(length int) []File {
		var files []File
		for ep := range 50 {
			files = append(files, File{Name: fmt.Sprintf("Show/Show - S%02dE%02d.mkv", ep/length+1, ep%length+1), Length: 1 << 30})
		}
		return files
	}
	if f, _, ok := PickInPack(split(25), 30, []int{30}, Scope{Season: 1, Listed: listed}); !ok || !strings.Contains(f.Name, "S02E05") {
		t.Errorf("episode 30 picked %q (%v), want S02E05", f.Name, ok)
	}
	for _, length := range []int{10, 12, 40} {
		if f, _, ok := PickInPack(split(length), 48, []int{48}, Scope{Season: 1, Listed: listed}); ok {
			t.Errorf("seasons of %d: guessed %q", length, f.Name)
		}
	}
}

func placesOf(lengths ...int) map[int]Place {
	out := map[int]Place{}
	for s, length := range lengths {
		for n := range length {
			out[len(out)+1] = Place{s + 1, n + 1}
		}
	}
	return out
}

func TestAPackCutIntoOtherSeasonsNeverGivesAnotherEpisode(t *testing.T) {
	for _, c := range []struct{ listed, pack []int }{
		{[]int{24, 12, 12}, []int{12, 12, 12, 12}},
		{[]int{24, 12, 12}, []int{12, 12, 12}},
		{[]int{24, 12}, []int{12, 12, 12}},
		{[]int{25, 25}, []int{12, 25, 13}},
		{[]int{24, 15}, []int{0, 26}},
		{[]int{12, 12, 24}, []int{12, 12, 12, 12}},
		{[]int{12, 24, 12}, []int{12, 12, 24}},
		{[]int{24, 12, 12}, []int{24, 12, 12}},
		{[]int{24, 12, 12}, []int{24, 12, 5}},
	} {
		listed, order := placesOf(c.listed...), placesOf(c.pack...)
		var files []File
		for ep := 1; ep <= len(order); ep++ {
			files = append(files, File{Name: fmt.Sprintf("Show/Show - S%02dE%02d.mkv", order[ep].Season, order[ep].Number), Length: 1 << 30})
		}
		for ep := 1; ep <= len(listed); ep++ {
			f, i, ok := PickInPack(files, ep, []int{ep}, Scope{Season: 1, Listed: listed})
			if ok && i != ep-1 && c.pack[0] != 0 || ok && c.pack[0] == 0 {
				t.Errorf("listed %v, pack %v: episode %d picked %q", c.listed, c.pack, ep, f.Name)
			}
			if slices.Equal(c.listed, c.pack) && !ok {
				t.Errorf("listed %v, pack %v: episode %d was not found", c.listed, c.pack, ep)
			}
		}
	}
}

func TestAFileTitledAsAnotherEpisodeIsNotTaken(t *testing.T) {
	scope := Scope{Season: 1, Listed: placesOf(12, 12), Named: map[int][]string{}}
	var files []File
	for ep := 1; ep <= 24; ep++ {
		title := fmt.Sprintf("Chapter of %s", strings.Repeat(string(rune('a'+ep)), 7))
		scope.Named[ep] = []string{title}
		at := scope.Listed[ep]
		switch ep {
		case 17:
			at.Number = 6
		case 18:
			at.Number = 5
		}
		files = append(files, File{Name: fmt.Sprintf("Show/Show - S%02dE%02d - %s.mkv", at.Season, at.Number, title), Length: 1 << 30})
	}
	for ep := 1; ep <= 24; ep++ {
		if f, i, ok := PickInPack(files, ep, []int{ep}, scope); ok && i != ep-1 || !ok && ep != 17 && ep != 18 {
			t.Errorf("episode %d picked %q (%v)", ep, f.Name, ok)
		}
	}
}

func TestANumberListedForAnotherEpisodeIsNotCountedThrough(t *testing.T) {
	var files []File
	for ep := 1; ep <= 24; ep++ {
		files = append(files, File{Name: fmt.Sprintf("Show/Show - S%02dE%02d.mkv", (ep-1)/12+1, ep), Length: 1 << 30})
	}
	if f, _, ok := PickInPack(files, 13, []int{13}, Scope{Season: 1, Listed: placesOf(12, 24)}); ok {
		t.Errorf("episode 13 picked %q, which is listed as episode 25", f.Name)
	}
}

func TestAFileNumberedBySeasonAloneIsTheEpisode(t *testing.T) {
	scope := Scope{Season: 1, Listed: map[int]Place{6: {1, 6}, 168: {7, 6}}}
	files := []File{{Name: "Show - S07E06.mkv", Length: 1 << 30}}
	if _, _, ok := PickInPack(files, 168, []int{168}, scope); !ok {
		t.Error("S07E06 was refused for the episode listed there")
	}
	files[0].Name = "Show - S08E06.mkv"
	if _, _, ok := PickInPack(files, 168, []int{168}, scope); ok {
		t.Error("another season's episode 6 was taken")
	}
}
