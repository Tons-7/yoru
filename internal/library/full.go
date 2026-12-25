package library

import (
	"context"
	"fmt"

	"yoru/internal/store"
	"yoru/internal/torrent"
)

type noRoom struct{ need int64 }

func (e noRoom) Error() string {
	return fmt.Sprintf("no room for %d MB under the storage limit", e.need>>20)
}

type fullStop struct {
	animeID int
	episode int
	need    int64
	again   func()
}

func (p *Prefetcher) stoppedFull(playing int, stop fullStop) {
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.full == nil {
		p.full = map[int]fullStop{}
	}
	p.full[playing] = stop
}

func (p *Prefetcher) takeFull(playing int) (fullStop, bool) {
	p.mu.Lock()
	defer p.mu.Unlock()
	stop, ok := p.full[playing]
	delete(p.full, playing)
	return stop, ok
}

func (p *Prefetcher) NoRoomFor(ctx context.Context, playing int) bool {
	if p == nil {
		return false
	}
	p.mu.Lock()
	stop, ok := p.full[playing]
	p.mu.Unlock()
	if !ok {
		return false
	}
	if count, _ := p.ahead(); count == 0 {
		return false
	}
	usage, err := p.store.CacheUsage(ctx)
	if err != nil {
		return false
	}
	if p.inEngine(ctx, stop.animeID, stop.episode) {
		p.takeFull(playing)
		return false
	}
	if usage.Budget <= 0 || usage.Bytes+stop.need <= usage.Budget {
		p.TryAgain(playing)
		return false
	}
	return true
}

func (p *Prefetcher) TryAgain(playing int) {
	if p == nil {
		return
	}
	if stop, ok := p.takeFull(playing); ok {
		stop.again()
	}
}

func (c *Cache) WatchedOf(ctx context.Context, animeID int) ([]store.CacheEntry, error) {
	entries, err := c.store.CacheEntries(ctx)
	if err != nil {
		return nil, err
	}
	going, _, err := c.goingWatched(ctx, animeID, "now", false, entries)
	if err != nil {
		return nil, err
	}
	var out []store.CacheEntry
	for _, list := range going {
		for _, e := range list {
			if e.Complete || !c.fetching(e) {
				out = append(out, e)
			}
		}
	}
	c.measure(ctx, out)
	return out, nil
}

func (c *Cache) RemoveWatched(ctx context.Context, animeID int) (int, error) {
	if c.Away() {
		return 0, torrent.ErrUnavailable
	}
	c.deleting.Lock()
	defer c.deleting.Unlock()
	c.mu.Lock()
	delete(c.undoable, animeID)
	c.mu.Unlock()
	return c.removeWatched(ctx, animeID, "now", false)
}
