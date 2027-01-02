package db

import (
	"context"
	"database/sql/driver"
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

type telling struct {
	driver driver.Driver
	dsn    string
	writes *writes
}

func (t telling) Driver() driver.Driver { return t.driver }

func (t telling) Connect(context.Context) (driver.Conn, error) {
	conn, err := t.driver.Open(t.dsn)
	if err != nil {
		return nil, err
	}
	if hooks, ok := conn.(sqlite.HookRegisterer); ok {
		hooks.RegisterCommitHook(func() int32 {
			t.writes.tell()
			return 0
		})
	}
	return conn, nil
}
