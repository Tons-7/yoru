package indexer

import (
	"context"
	"fmt"
	"sync"
	"time"

	"golang.org/x/sync/singleflight"
)

const (
	searchTTL = 3 * time.Minute
	emptyTTL  = 30 * time.Second
)

type cachedSearch struct {
	results []Torrent
	expires time.Time
}

type Cached struct {
	source Source

	mu       sync.Mutex
	entries  map[string]cachedSearch
	inflight singleflight.Group

	asking   int
	heard    time.Time
	failures int
}

func NewCached(source Source) *Cached {
	return &Cached{source: source, entries: map[string]cachedSearch{}}
}

const (
	sitePatience    = 4 * time.Second
	failingPatience = time.Second
	failuresToDoubt = 2
	doubtsForgotten = 5 * time.Minute
)

func (c *Cached) patience() time.Duration {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.asking == 0 {
		return sitePatience
	}
	limit := sitePatience
	if c.failures >= failuresToDoubt {
		limit = failingPatience
	}
	return limit - time.Since(c.heard)
}

func (c *Cached) asked() {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.asking == 0 {
		if time.Since(c.heard) > doubtsForgotten {
			c.failures = 0
		}
		c.heard = time.Now()
	}
	c.asking++
}

func (c *Cached) answered(err error) {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.asking--
	c.heard = time.Now()
	if err != nil {
		c.failures++
	} else {
		c.failures = 0
	}
}

func (c *Cached) Name() string { return c.source.Name() }

func (c *Cached) Search(ctx context.Context, q Query) ([]Torrent, error) {
	key := fmt.Sprintf("%s\x00%s\x00%d\x00%s\x00%d", q.Text, q.Category, q.Filter, q.Uploader, q.Limit)

	c.mu.Lock()
	entry, ok := c.entries[key]
	if ok && time.Now().After(entry.expires) {
		delete(c.entries, key)
		ok = false
	}
	c.mu.Unlock()
	if ok {
		return entry.results, nil
	}
	if err := ctx.Err(); err != nil {
		return nil, err
	}

	flight := key
	if inBackground(ctx) {
		flight += "\x00background"
	}
	ch := c.inflight.DoChan(flight, func() (any, error) {
		sctx, cancel := context.WithTimeout(context.WithoutCancel(ctx), sharedSearchTimeout)
		defer cancel()
		c.asked()
		results, err := c.source.Search(sctx, q)
		c.answered(err)
		if err == nil {
			c.store(key, results)
		}
		return results, err
	})
	select {
	case <-ctx.Done():
		return nil, ctx.Err()
	case r := <-ch:
		results, _ := r.Val.([]Torrent)
		return results, r.Err
	}
}

const sharedSearchTimeout = 2 * time.Minute

func (c *Cached) store(key string, results []Torrent) {
	c.mu.Lock()
	now := time.Now()
	for k, e := range c.entries {
		if now.After(e.expires) {
			delete(c.entries, k)
		}
	}
	keep := searchTTL
	if len(results) == 0 {
		keep = emptyTTL
	}
	c.entries[key] = cachedSearch{results: results, expires: now.Add(keep)}
	c.mu.Unlock()
}
