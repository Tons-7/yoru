package udp

import (
	"context"
	"sync"
)

type ctxMutex struct {
	once sync.Once
	held chan struct{}
}

func (m *ctxMutex) slot() chan struct{} {
	m.once.Do(func() { m.held = make(chan struct{}, 1) })
	return m.held
}

func (m *ctxMutex) LockCtx(ctx context.Context) error {
	if err := context.Cause(ctx); err != nil {
		return err
	}
	select {
	case m.slot() <- struct{}{}:
		return nil
	case <-ctx.Done():
		return context.Cause(ctx)
	}
}

func (m *ctxMutex) Unlock() {
	<-m.slot()
}
