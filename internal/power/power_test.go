package power

import (
	"errors"
	"log/slog"
	"testing"
)

func TestKeeperHoldsOnceAndLetsGo(t *testing.T) {
	var held, released, asked int
	k := New(slog.New(slog.DiscardHandler))
	k.hold = func(string) (func(), error) {
		asked++
		held++
		return func() { released++ }, nil
	}
	k.Set("another device is watching")
	k.Set("another device is watching")
	if held != 1 {
		t.Fatalf("%d holds for one reason", held)
	}
	k.Set("downloads are running")
	if on, why := k.Awake(); !on || why != "downloads are running" || held != 2 || released != 1 {
		t.Fatalf("awake %v (%q) after %d holds and %d releases, want a new hold with the new reason", on, why, held, released)
	}
	k.Set("")
	k.Set("")
	if on, _ := k.Awake(); on || released != 2 {
		t.Fatalf("awake %v after %d releases, want the last hold let go once", on, released)
	}

	asked = 0
	k.hold = func(string) (func(), error) { asked++; return nil, errors.New("no tool") }
	k.Set("downloads are running")
	k.Set("downloads are running")
	if on, _ := k.Awake(); on || asked != 1 || k.Problem() != "no tool" {
		t.Fatalf("awake %v after %d tries (%q), want one failed try", on, asked, k.Problem())
	}
	k.Set("")
	if k.Problem() != "" {
		t.Errorf("the problem outlived the busy spell: %q", k.Problem())
	}
	k.Set("downloads are running")
	if asked != 2 {
		t.Errorf("a new busy spell didn't try again: %d tries", asked)
	}

	k.Set("")
	k.hold = func(string) (func(), error) { return func() {}, nil }
	k.Set("another device is watching")
	asked = 0
	k.hold = func(string) (func(), error) { asked++; return nil, errors.New("no tool") }
	k.Set("downloads are running")
	k.Set("downloads are running")
	if on, why := k.Awake(); !on || why != "another device is watching" || asked != 1 {
		t.Errorf("awake %v (%q) after %d tries, want the old hold kept and one failed try", on, why, asked)
	}
}

func TestHoldTakesAndReleases(t *testing.T) {
	release, err := hold("a test")
	if err != nil {
		t.Skip("no power request here:", err)
	}
	release()
}
