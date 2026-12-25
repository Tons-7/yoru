package containers

import (
	"slices"

	"yoru/internal/bt/dht/int160"
	"yoru/internal/bt/dht/types"
)

type addrMaybeId = types.AddrMaybeId

type AddrMaybeIdsByDistance struct {
	target int160.T
	items  []addrMaybeId
}

func (me *AddrMaybeIdsByDistance) find(x addrMaybeId) (int, bool) {
	return slices.BinarySearchFunc(me.items, x, func(l, r addrMaybeId) int {
		switch {
		case l.CloserThan(r, me.target):
			return -1
		case r.CloserThan(l, me.target):
			return 1
		default:
			return 0
		}
	})
}

func (me *AddrMaybeIdsByDistance) Next() addrMaybeId {
	return me.items[0]
}

func (me *AddrMaybeIdsByDistance) Delete(x addrMaybeId) {
	if i, ok := me.find(x); ok {
		me.items = slices.Delete(me.items, i, i+1)
	}
}

func (me *AddrMaybeIdsByDistance) Len() int {
	return len(me.items)
}

func (me *AddrMaybeIdsByDistance) Add(x addrMaybeId) {
	if i, ok := me.find(x); !ok {
		me.items = slices.Insert(me.items, i, x)
	}
}

func NewAddrMaybeIdsByDistance(target int160.T) AddrMaybeIdsByDistance {
	return AddrMaybeIdsByDistance{target: target}
}
