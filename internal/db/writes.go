package db

import (
	"context"
	"sync"

	"modernc.org/sqlite"
)

type writes struct {
	mu   sync.Mutex
	next chan struct{}
}

func (w *writes) wait() <-chan struct{} {
	w.mu.Lock()
	defer w.mu.Unlock()
	if w.next == nil {
		w.next = make(chan struct{})
	}
	return w.next
}

func (w *writes) tell() {
	w.mu.Lock()
	defer w.mu.Unlock()
	if w.next != nil {
		close(w.next)
		w.next = nil
	}
}

func (d *DB) NextWrite() <-chan struct{} { return d.writes.wait() }

func (d *DB) tellWrites() error {
	conn, err := d.W.Conn(context.Background())
	if err != nil {
		return err
	}
	defer conn.Close()
	return conn.Raw(func(c any) error {
		if hooks, ok := c.(sqlite.HookRegisterer); ok {
			hooks.RegisterCommitHook(func() int32 {
				d.writes.tell()
				return 0
			})
		}
		return nil
	})
}
