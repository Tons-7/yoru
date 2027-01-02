package main

import (
	"slices"
	"testing"
)

func TestTheWatchedServerNeverHandsOverToACopyOfItself(t *testing.T) {
	for _, args := range [][]string{nil, {"--wait-for", "12"}, {"--wait-for", "12", "--browser"}} {
		if got := watched(args); len(got) == 0 || got[0] != "--from-app" || slices.Contains(got, "--wait-for") {
			t.Errorf("%v starts with %v", args, got)
		}
	}
}
