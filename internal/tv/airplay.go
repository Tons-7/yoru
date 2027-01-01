package tv

import (
	"context"
	"errors"
	"net"
	"sync"
	"time"
)

const (
	AirPlay   Kind = "airplay"
	AirPlayID      = "airplay"
)

var macSilentFor = 12 * time.Second

func Mac() Device { return Device{ID: AirPlayID, Name: "your TV", Kind: AirPlay} }

func Home() (net.IP, bool) {
	all := homes()
	if len(all) == 0 {
		return nil, false
	}
	return all[0], true
}

type Told struct {
	Key     string  `json:"key"`
	Phase   Phase   `json:"phase"`
	At      float64 `json:"at"`
	Length  float64 `json:"length"`
	Volume  float64 `json:"volume"`
	Problem string  `json:"problem"`
}

type Order struct {
	What string  `json:"what"`
	To   float64 `json:"to"`
}

type Orders struct {
	Key    string  `json:"key"`
	URL    string  `json:"url"`
	At     float64 `json:"at"`
	Orders []Order `json:"orders"`
	Over   bool    `json:"over"`
}

type Page struct {
	*shown
	items []Item

	mu      sync.Mutex
	on      int
	waiting []Order
	quiet   *time.Timer
}

func playAirPlay(items []Item) *Page {
	p := &Page{shown: newShown(items[0]), items: items}
	p.quiet = time.AfterFunc(macSilentFor, func() {
		p.change(func(state *State) { state.Phase = Left })
	})
	return p
}

func (p *Page) order(what string, to float64) {
	p.mu.Lock()
	defer p.mu.Unlock()
	p.waiting = append(p.waiting, Order{what, to})
}

func (p *Page) Tell(told Told) Orders {
	p.quiet.Reset(macSilentFor)
	p.mu.Lock()
	defer p.mu.Unlock()
	item := p.items[p.on]
	if told.Key == item.Key && len(p.waiting) == 0 {
		switch {
		case told.Phase == Ended && p.on+1 < len(p.items):
			p.on++
			item = p.items[p.on]
			p.change(func(state *State) {
				*state = State{Phase: Loading, Key: item.Key, At: item.At, Volume: told.Volume}
			})
		case told.Phase != "":
			p.change(func(state *State) {
				*state = State{Phase: told.Phase, Key: told.Key, At: told.At, Length: told.Length, Volume: told.Volume, Problem: told.Problem}
			})
		}
	}
	orders := Orders{Key: item.Key, URL: item.URL, At: item.At, Orders: p.waiting, Over: p.State().Phase.Over()}
	p.waiting = nil
	return orders
}

func (p *Page) busy() error {
	if p.State().Length <= 0 {
		return errors.New("the episode is still opening")
	}
	return nil
}

func (p *Page) SetPlaying(_ context.Context, playing bool) error {
	if err := p.busy(); err != nil {
		return err
	}
	what, phase := "pause", Paused
	if playing {
		what, phase = "play", Playing
	}
	p.order(what, 0)
	p.change(func(state *State) { state.Phase = phase })
	return nil
}

func (p *Page) Seek(_ context.Context, to float64) error {
	if err := p.busy(); err != nil {
		return err
	}
	p.order("seek", to)
	p.change(func(state *State) { state.At = to })
	return nil
}

func (p *Page) SetVolume(_ context.Context, to float64) error {
	p.order("volume", to)
	p.change(func(state *State) { state.Volume = to })
	return nil
}

func (p *Page) Stop(context.Context) error {
	p.Leave()
	return nil
}

func (p *Page) Leave() {
	p.quiet.Stop()
	p.change(func(state *State) { state.Phase = Left })
}
