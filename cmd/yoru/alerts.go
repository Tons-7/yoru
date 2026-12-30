package main

import (
	"context"
	"log/slog"
	"slices"
	"sync"
	"time"

	"yoru/internal/push"
	"yoru/internal/store"
)

const (
	alertsGather = 3 * time.Second
	alertsAtOnce = 100
)

type alerts struct {
	here func() bool
	show func(ctx context.Context, ids []int64) error
	send func(ctx context.Context, a push.Alert, wanted func(store.PushSubscription) bool)
	log  *slog.Logger

	mu     sync.Mutex
	next   *alertBatch
	latest chan struct{}
}

type alertBatch struct {
	ids    []int64
	before chan struct{}
	done   chan struct{}
	err    error
}

func everyDevice(store.PushSubscription) bool      { return true }
func otherDevices(sub store.PushSubscription) bool { return sub.Paired }
func thisComputer(sub store.PushSubscription) bool { return !sub.Paired }

func (a *alerts) tell(ctx context.Context, id int64, alert push.Alert) {
	if !a.here() {
		a.send(ctx, alert, everyDevice)
		return
	}
	var others sync.WaitGroup
	others.Go(func() { a.send(ctx, alert, otherDevices) })
	if !a.shown(ctx, id) {
		a.send(ctx, alert, thisComputer)
	}
	others.Wait()
}

func (a *alerts) shown(ctx context.Context, id int64) bool {
	a.mu.Lock()
	b := a.next
	if b == nil || len(b.ids) >= alertsAtOnce {
		b = &alertBatch{before: a.latest, done: make(chan struct{})}
		a.next, a.latest = b, b.done
		go a.run(b)
	}
	b.ids = append(b.ids, id)
	a.mu.Unlock()
	select {
	case <-b.done:
		return b.err == nil
	case <-ctx.Done():
		return false
	}
}

func (a *alerts) run(b *alertBatch) {
	time.Sleep(alertsGather)
	if b.before != nil {
		<-b.before
	}
	a.mu.Lock()
	if a.next == b {
		a.next = nil
	}
	ids := slices.Sorted(slices.Values(b.ids))
	a.mu.Unlock()
	if b.err = a.show(context.Background(), ids); b.err != nil {
		a.log.Info("the app didn't show the alerts; browsers on this computer get them", "alerts", len(ids), "err", b.err)
	}
	close(b.done)
}
