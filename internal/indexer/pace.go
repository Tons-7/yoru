package indexer

import (
	"context"
	"fmt"
	"net/http"
	"strconv"
	"strings"
	"sync/atomic"
	"time"

	"golang.org/x/time/rate"
)

type backgroundKey struct{}

func Background(ctx context.Context) context.Context {
	return context.WithValue(ctx, backgroundKey{}, true)
}

func inBackground(ctx context.Context) bool { return ctx.Value(backgroundKey{}) != nil }

type pace struct {
	limiter *rate.Limiter
	blocked atomic.Int64
	refusal atomic.Int64
}

type Paused struct {
	Status int
	Wait   time.Duration
}

func (p *Paused) Error() string {
	return fmt.Sprintf("HTTP %d (asked to wait %s)", p.Status, p.Wait.Round(time.Second))
}

const backgroundLook = 100 * time.Millisecond

func (p *pace) turn(ctx context.Context) error {
	if err := p.backedOff(); err != nil {
		return err
	}
	if inBackground(ctx) {
		for !p.limiter.Allow() {
			select {
			case <-ctx.Done():
				return ctx.Err()
			case <-time.After(backgroundLook):
			}
		}
	} else if err := p.limiter.Wait(ctx); err != nil {
		return err
	}
	return p.backedOff()
}

func (p *pace) backedOff() error {
	if until := p.blocked.Load(); until > time.Now().UnixNano() {
		return &Paused{Status: int(p.refusal.Load()), Wait: time.Until(time.Unix(0, until))}
	}
	return nil
}

func (p *pace) backOff(res *http.Response) {
	if res.StatusCode != http.StatusTooManyRequests && res.StatusCode != http.StatusServiceUnavailable {
		return
	}
	wait := time.Minute
	if s, err := strconv.Atoi(strings.TrimSpace(res.Header.Get("Retry-After"))); err == nil && s > 0 {
		wait = min(time.Duration(s)*time.Second, 10*time.Minute)
	}
	until := time.Now().Add(wait).UnixNano()
	p.refusal.Store(int64(res.StatusCode))
	for {
		old := p.blocked.Load()
		if old >= until || p.blocked.CompareAndSwap(old, until) {
			return
		}
	}
}
