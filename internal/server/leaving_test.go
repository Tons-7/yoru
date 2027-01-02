package server

import "testing"

func TestLeavingEndsOnlyThatStart(t *testing.T) {
	var l leaving
	first, done := l.start(t.Context(), "one")
	second, other := l.start(t.Context(), "two")
	defer other()
	l.leave("one")
	if first.Err() == nil || second.Err() != nil {
		t.Errorf("first %v, second %v; want only the first ended", first.Err(), second.Err())
	}
	done()
	if len(l.plays) != 1 {
		t.Errorf("%d starts kept, want the one still running", len(l.plays))
	}
}

func TestLeavingBeforeTheStartArrives(t *testing.T) {
	var l leaving
	l.leave("early")
	if ctx, _ := l.start(t.Context(), "early"); ctx.Err() == nil {
		t.Error("a start that was left before it arrived went on")
	}
	if ctx, done := l.start(t.Context(), ""); ctx.Err() != nil {
		t.Error("a start without a ticket was ended")
	} else {
		done()
	}
}
