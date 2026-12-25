//go:build !noboltdb

package storage

import (
	"errors"
	"fmt"
	"os"
	"runtime/debug"
	"sync"
	"sync/atomic"

	"go.etcd.io/bbolt"
)

var errRecordLost = errors.New("the record of finished pieces can't be reached any more")

type guardedBolt struct {
	*bbolt.DB
	file     *os.File
	starting sync.Mutex
	writing  sync.Mutex
	lost     atomic.Bool
}

func (g *guardedBolt) View(f func(*bbolt.Tx) error) (err error) {
	defer debug.SetPanicOnFault(debug.SetPanicOnFault(true))
	defer g.caught(true, &err)
	tx, err := g.begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	return f(tx)
}

func (g *guardedBolt) begin() (tx *bbolt.Tx, err error) {
	g.starting.Lock()
	defer g.starting.Unlock()
	if g.lost.Load() {
		return nil, errRecordLost
	}
	defer g.caught(true, &err)
	return g.DB.Begin(false)
}

func (g *guardedBolt) Update(f func(*bbolt.Tx) error) (err error) {
	defer debug.SetPanicOnFault(debug.SetPanicOnFault(true))
	g.writing.Lock()
	defer g.writing.Unlock()
	if g.lost.Load() {
		return errRecordLost
	}
	defer g.caught(false, &err)
	return g.DB.Update(f)
}

func (g *guardedBolt) Close() error {
	if g.lost.Load() {
		return g.file.Close()
	}
	return g.DB.Close()
}

func (g *guardedBolt) caught(reading bool, err *error) {
	r := recover()
	if r == nil {
		return
	}
	if _, fault := r.(interface{ Addr() uintptr }); fault || reading {
		g.lost.Store(true)
	}
	*err = fmt.Errorf("the record of finished pieces: %v", r)
}
