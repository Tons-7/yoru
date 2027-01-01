package tv

import (
	"context"
	"encoding/json"
	"errors"
	"sync"
	"time"
)

type Kind string

const (
	Cast Kind = "cast"
	DLNA Kind = "dlna"
)

type Device struct {
	ID      string
	Name    string
	Model   string
	Kind    Kind
	Address string

	transport string
	rendering string
}

type Track struct {
	URL      string
	Language string
	Title    string
}

type Item struct {
	Key      string
	URL      string
	Type     string
	Title    string
	Subtitle string
	Artwork  string
	At       float64
	Track    *Track
}

type Phase string

const (
	Connecting Phase = "connecting"
	Loading    Phase = "loading"
	Playing    Phase = "playing"
	Paused     Phase = "paused"
	Ended      Phase = "ended"
	Left       Phase = "left"
	Failed     Phase = "failed"
)

func (p Phase) Over() bool { return p == Ended || p == Left || p == Failed }

type State struct {
	Phase   Phase
	Key     string
	At      float64
	Length  float64
	Volume  float64
	Problem string
}

var (
	ErrGone    = errors.New("the TV can't be reached")
	ErrRefused = errors.New("the TV refused to play this")
)

type Remote interface {
	State() State
	SetPlaying(ctx context.Context, playing bool) error
	Seek(ctx context.Context, to float64) error
	SetVolume(ctx context.Context, to float64) error
	Stop(ctx context.Context) error
	Leave()
	Done() <-chan struct{}
}

func Play(device Device, items []Item, style json.RawMessage) Remote {
	switch device.Kind {
	case DLNA:
		return playDLNA(device, items)
	case AirPlay:
		return playAirPlay(items)
	}
	return playCast(device, items, style)
}

type shown struct {
	mu    sync.Mutex
	state State
	asOf  time.Time
	over  chan struct{}
}

func newShown(first Item) *shown {
	return &shown{state: State{Phase: Connecting, Key: first.Key, At: first.At, Volume: -1}, asOf: time.Now(), over: make(chan struct{})}
}

func (s *shown) State() State {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.settle()
	return s.state
}

func (s *shown) settle() {
	now := time.Now()
	if s.state.Phase == Playing {
		s.state.At += now.Sub(s.asOf).Seconds()
		if s.state.Length > 0 {
			s.state.At = min(s.state.At, s.state.Length)
		}
	}
	s.asOf = now
}

func (s *shown) Done() <-chan struct{} { return s.over }

func (s *shown) change(with func(*State)) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.state.Phase.Over() {
		return
	}
	s.settle()
	with(&s.state)
	if s.state.Phase.Over() {
		close(s.over)
	}
}

func (s *shown) fail(err error) {
	s.change(func(state *State) { state.Phase, state.Problem = Failed, err.Error() })
}
