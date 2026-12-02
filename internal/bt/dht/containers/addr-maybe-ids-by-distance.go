package containers

import (
	"slices"

	"yoru/internal/bt/dht/int160"
	"yoru/internal/bt/dht/types"
)

type addrMaybeId = types.AddrMaybeId

type AddrMaybeIdsByDistance interface {
	Add(addrMaybeId) AddrMaybeIdsByDistance
	Next() addrMaybeId
	Delete(addrMaybeId) AddrMaybeIdsByDistance
	Len() int
}

type byDistance struct {
	target int160.T
	items  []addrMaybeId
}

func (me byDistance) find(x addrMaybeId) (int, bool) {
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

func (me byDistance) Next() addrMaybeId {
	return me.items[0]
}

func (me byDistance) Delete(x addrMaybeId) AddrMaybeIdsByDistance {
	i, ok := me.find(x)
	if !ok {
		return me
	}
	return byDistance{me.target, slices.Delete(slices.Clone(me.items), i, i+1)}
}

func (me byDistance) Len() int {
	return len(me.items)
}

func (me byDistance) Add(x addrMaybeId) AddrMaybeIdsByDistance {
	i, ok := me.find(x)
	if ok {
		return me
	}
	return byDistance{me.target, slices.Insert(slices.Clone(me.items), i, x)}
}

func NewImmutableAddrMaybeIdsByDistance(target int160.T) AddrMaybeIdsByDistance {
	return byDistance{target: target}
}
