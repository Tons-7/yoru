package player

import (
	"sync"
	"time"
)

type Desktop struct {
	InFront func(pid int) bool
	Raise   func() func(pid int)
}

const watchedLately = 30 * time.Second

type desk struct {
	Desktop

	mu            sync.Mutex
	asked, inside time.Time
}

func (d *desk) note(pid int, now time.Time) {
	d.mu.Lock()
	defer d.mu.Unlock()
	if d.InFront == nil || now.Sub(d.asked) < time.Second {
		return
	}
	d.asked = now
	if d.InFront(pid) {
		d.inside = now
	}
}

func (d *desk) raiser(follows bool, now time.Time) func(pid int) {
	d.mu.Lock()
	defer d.mu.Unlock()
	if d.Raise == nil || follows && now.Sub(d.inside) >= watchedLately {
		return func(int) {}
	}
	return d.Raise()
}
