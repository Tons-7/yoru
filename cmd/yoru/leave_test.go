package main

import (
	"context"
	"log/slog"
	"strings"
	"testing"
)

func TestLeavingAsksOnlyWhileSomethingPlays(t *testing.T) {
	const phone = "Chrome on Android is watching Frieren, episode 5"
	for name, c := range map[string]struct {
		stops       []string
		yes, canAsk bool
		asks, exits int
	}{
		"nothing plays":                 {nil, false, true, 0, 1},
		"a phone plays, kept running":   {[]string{phone}, false, true, 1, 0},
		"a phone plays, exited":         {[]string{phone}, true, true, 1, 1},
		"a phone plays, no way to ask":  {[]string{phone}, false, false, 1, 1},
		"two things play, kept running": {[]string{phone, "Your watch-together room, with 1 friend in it"}, false, true, 1, 0},
	} {
		asks, exits := 0, 0
		l := &leaving{
			stops: func() []string { return c.stops },
			ask: func(_ context.Context, title, text, yes, no string) (bool, bool) {
				asks++
				for _, stop := range c.stops {
					if !strings.Contains(text, stop) {
						t.Errorf("%s: the question doesn't say %q: %q", name, stop, text)
					}
				}
				if title != "Exit Yoru?" || yes != "Exit Yoru" || no != "Keep it running" {
					t.Errorf("%s: asked %q with %q and %q", name, title, yes, no)
				}
				return c.yes, c.canAsk
			},
			exit: func() { exits++ },
			log:  slog.New(slog.DiscardHandler),
		}
		l.leave(t.Context(), "window closed")
		if asks != c.asks || exits != c.exits {
			t.Errorf("%s: asked %d times and exited %d times, want %d and %d", name, asks, exits, c.asks, c.exits)
		}
	}
}

func TestLeavingAsksOnceAtATime(t *testing.T) {
	asks, exits := 0, 0
	var l *leaving
	l = &leaving{
		stops: func() []string { return []string{"a phone"} },
		ask: func(ctx context.Context, _, _, _, _ string) (bool, bool) {
			if asks++; asks == 1 {
				l.leave(ctx, "exit chosen in the tray")
			}
			return false, true
		},
		exit: func() { exits++ },
		log:  slog.New(slog.DiscardHandler),
	}
	l.leave(t.Context(), "window closed")
	if asks != 1 || exits != 0 {
		t.Fatalf("asked %d times and exited %d times while the first question was open", asks, exits)
	}
	l.leave(t.Context(), "window closed")
	if asks != 2 {
		t.Error("a later close no longer asks")
	}
	l.stops = func() []string { return nil }
	l.leave(t.Context(), "window closed")
	l.leave(t.Context(), "app closed")
	if asks != 2 || exits != 1 {
		t.Errorf("asked %d times and exited %d times, want one exit", asks, exits)
	}
	l.left.Store(false)
	exits = 0
	stopping, stop := context.WithCancel(t.Context())
	stop()
	l.leave(stopping, "window closed")
	if asks != 2 || exits != 0 {
		t.Error("asked while Yoru was already stopping")
	}
}
