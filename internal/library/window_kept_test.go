package library

import (
	"context"
	"sync"
	"testing"

	"yoru/internal/player"
	"yoru/internal/store"
)

type windowPlayer struct {
	mu     sync.Mutex
	events chan player.Event
	open   bool
	plays  int
}

func (w *windowPlayer) Play(context.Context, player.Options) error {
	w.Stop()
	w.mu.Lock()
	defer w.mu.Unlock()
	w.events, w.open = make(chan player.Event, 8), true
	w.plays++
	return nil
}

func (w *windowPlayer) Events() <-chan player.Event {
	w.mu.Lock()
	defer w.mu.Unlock()
	return w.events
}

func (w *windowPlayer) Stop() { w.close(player.Event{Kind: player.EventExit}) }

func (w *windowPlayer) close(last player.Event) {
	w.mu.Lock()
	defer w.mu.Unlock()
	if w.open {
		w.open = false
		w.events <- last
	}
}

func (w *windowPlayer) at(position float64) {
	w.mu.Lock()
	defer w.mu.Unlock()
	w.events <- at(position, 1400)
}

func (w *windowPlayer) Running() bool {
	w.mu.Lock()
	defer w.mu.Unlock()
	return w.open
}

func (w *windowPlayer) opened() int {
	w.mu.Lock()
	defer w.mu.Unlock()
	return w.plays
}

func windowPlayback(t *testing.T) (*Playback, *windowPlayer) {
	t.Helper()
	p, _ := desktopPlayback(t)
	mpv := &windowPlayer{}
	p.player = mpv
	return p, mpv
}

func fromPage(arrival string, episode int) PlayRequest {
	req := byHand(9, episode)
	req.Arrival = arrival
	return req
}

func TestComingBackToThePageKeepsThePlayerWindow(t *testing.T) {
	ctx := t.Context()
	otherShow, dub, picked := fromPage(ArrivalBack, 1), fromPage("open", 2), fromPage("open", 2)
	otherShow.AnimeID = 10
	dub.Prefs.Audio = "dub"
	picked.InfoHash = goodHash
	for name, c := range map[string]struct {
		req   PlayRequest
		plays int
		shows int
	}{
		"the page again":                     {fromPage("open", 2), 1, 2},
		"back to it":                         {fromPage(ArrivalBack, 2), 1, 2},
		"back to the episode it began with":  {fromPage(ArrivalBack, 1), 1, 2},
		"the page following along":           {fromPage(ArrivalMoved, 2), 1, 2},
		"the page following a little behind": {fromPage(ArrivalMoved, 1), 1, 2},
		"another episode chosen":             {fromPage("open", 3), 2, 3},
		"another show":                       {otherShow, 2, 1},
		"the other audio":                    {dub, 2, 2},
		"started on purpose":                 {byHand(9, 2), 2, 2},
	} {
		p, mpv := windowPlayback(t)
		if _, err := p.Start(ctx, byHand(9, 2)); err != nil {
			t.Fatal(err)
		}
		s, err := p.Start(ctx, c.req)
		if err != nil {
			t.Errorf("%s: %v", name, err)
			continue
		}
		if mpv.opened() != c.plays || s.Episode != c.shows || s.AnimeID != c.req.AnimeID || s.Player != "mpv" {
			t.Errorf("%s: %d windows opened, page shows %+v; want %d and episode %d", name, mpv.opened(), s, c.plays, c.shows)
		}
		p.ClosePlayers(windowCloses)
	}

	p, _ := windowPlayback(t)
	if _, err := p.Start(ctx, byHand(9, 2)); err != nil {
		t.Fatal(err)
	}
	if p.alreadyOpen(ctx, picked) != nil {
		t.Error("another release was asked for, and the window kept the old one")
	}
	p.WithPlayer("vlc", &windowPlayer{})
	if err := p.store.SetSetting(ctx, "playback.player", "vlc"); err != nil {
		t.Fatal(err)
	}
	if p.alreadyOpen(ctx, fromPage(ArrivalBack, 2)) != nil {
		t.Error("VLC was chosen meanwhile, and mpv stayed")
	}
	p.ClosePlayers(windowCloses)
}

func TestThePageFollowsAClosedPlayerWithoutOpeningIt(t *testing.T) {
	ctx := t.Context()
	p, mpv := windowPlayback(t)
	if p.ExternalShown() {
		t.Error("nothing played yet, and the page is told to move")
	}
	if _, err := p.Start(ctx, byHand(9, 1)); err != nil {
		t.Fatal(err)
	}
	mpv.at(1380)
	mpv.close(player.Event{Kind: player.EventEnd, Reason: "eof"})
	eventually(t, "episode 2 to open by itself", func() bool {
		_, episode, _ := p.External()
		return episode == 2 && p.ExternalShown() && !p.ExternalNext()
	})
	alone := p.turn.alone
	if s, err := p.Start(ctx, fromPage(ArrivalMoved, 2)); err != nil || s.Episode != 2 || mpv.opened() != 2 || p.turn.alone != alone {
		t.Fatalf("following: %+v %v, %d windows, %d episodes untouched, want %d", s, err, mpv.opened(), p.turn.alone, alone)
	}
	p.ClosePlayers(windowCloses)
	if s, err := p.Start(ctx, fromPage(ArrivalMoved, 2)); err != nil || s.Episode != 2 || s.Player != "mpv" || mpv.opened() != 2 {
		t.Fatalf("following a closed window: %+v %v, %d windows, want no third", s, err, mpv.opened())
	}
	if _, err := p.Start(ctx, fromPage("open", 2)); err != nil || mpv.opened() != 3 {
		t.Fatalf("opening it again: %v, %d windows, want a third", err, mpv.opened())
	}
	p.ClosePlayers(windowCloses)
}

func TestTheBrowserTakesOverWhereThePlayerWas(t *testing.T) {
	ctx := t.Context()
	p, mpv := windowPlayback(t)
	p.GiveWayToBrowser(ctx)
	if _, err := p.Start(ctx, byHand(9, 1)); err != nil {
		t.Fatal(err)
	}
	mpv.at(600)
	mpv.at(604)
	p.GiveWayToBrowser(ctx)
	if mpv.Running() || p.InWindow(9, 1) {
		t.Error("mpv still plays beside the browser")
	}
	if at, _ := p.store.ResumeAt(ctx, 9, "1"); at != 604 {
		t.Errorf("the browser would start at %v, want 604", at)
	}
	if _, err := p.store.SavePlayback(ctx, store.PlaybackState{AnimeID: 9, EpKey: "1", Position: 700, Duration: 1400}); err != nil {
		t.Fatal(err)
	}
	p.GiveWayToBrowser(ctx)
	if at, _ := p.store.ResumeAt(ctx, 9, "1"); at != 700 {
		t.Errorf("a closed window changed the place to %v", at)
	}
}
