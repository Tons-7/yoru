package tray

import (
	"slices"
	"strings"
	"testing"
)

func labels(o Options) []string {
	var out []string
	for _, item := range o.items() {
		out = append(out, item.Label)
	}
	return out
}

func TestTheMenuGrowsOnlyWithTheApp(t *testing.T) {
	did := ""
	do := func(what string) func() { return func() { did = what } }
	give := func(item Item) func() Item { return func() Item { return item } }
	plain := Options{Open: do("open"), Exit: do("exit")}
	today := []string{"Open Yoru", "", "Exit Yoru"}
	if got := labels(plain); !slices.Equal(got, today) {
		t.Errorf("without the app: %q", got)
	}
	empty := plain
	empty.Play, empty.Downloads = give(Item{}), give(Item{})
	if got := labels(empty); !slices.Equal(got, today) {
		t.Errorf("with nothing to add: %q", got)
	}
	whole := plain
	whole.Play = give(Item{"Play Tom & Jerry\t\n Ep 2", do("play")})
	whole.Downloads = give(Item{"Pause all downloads", do("pause")})
	want := []string{"Play Tom && Jerry Ep 2", "Open Yoru", "", "Pause all downloads", "", "Exit Yoru"}
	if got := labels(whole); !slices.Equal(got, want) {
		t.Errorf("with the app: %q", got)
	}
	for i, wants := range map[int]string{0: "play", 1: "open", 3: "pause", 5: "exit"} {
		if whole.items()[i].Do(); did != wants {
			t.Errorf("line %d does %q, want %q", i, did, wants)
		}
	}
	if got := label(strings.Repeat("長", 200)); len([]rune(got)) != mostLetters {
		t.Errorf("%d letters", len([]rune(got)))
	}
}
