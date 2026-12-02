package film

import "testing"

func TestNamedNeedsTheFilmsOwnWords(t *testing.T) {
	for _, c := range []struct {
		film, name string
		want       bool
	}{
		{"ch5", "[G] Kara no Kyoukai - Mujun Rasen [1080p]", true},
		{"ch5", "[G] the Garden of sinners Chapter 5 - Paradox Paradigm [BD]", true},
		{"ch5", "[G] Kara no Kyoukai 5 [1080p]", false},
		{"ch5", "[G] Kara no Kyoukai [1080p]", false},
		{"ch5", "[G] Kara no Kyoukai - Garan no Dou [1080p]", false},
		{"ch4", "[G] Kara no Kyoukai - Garan no Dou [1080p]", true},
	} {
		if got := keyFor(c.film).Named(c.name); got != c.want {
			t.Errorf("%s named by %q: %v, want %v", c.film, c.name, got, c.want)
		}
	}
}
