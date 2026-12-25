package bt

import (
	"cmp"
	"hash/maphash"

	"github.com/anacrolix/multiless"
	"github.com/google/btree"
)

type prioritizedPeersItem struct {
	prio peerPriority
	p    PeerInfo
	hash int64
}

var hashSeed = maphash.MakeSeed()

func newPrioritizedItem(prio peerPriority, p PeerInfo) prioritizedPeersItem {
	var h maphash.Hash
	h.SetSeed(hashSeed)
	h.WriteString(p.Addr.String())
	return prioritizedPeersItem{prio: prio, p: p, hash: int64(h.Sum64())}
}

func prioritizedLess(a, b prioritizedPeersItem) bool {
	return multiless.New().Bool(
		a.p.Trusted, b.p.Trusted).Then(
		cmp.Compare(a.prio, b.prio)).Then(
		cmp.Compare(a.hash, b.hash),
	).Less()
}

type prioritizedPeers struct {
	om      *btree.BTreeG[prioritizedPeersItem]
	getPrio func(PeerInfo) peerPriority
}

func newPrioritizedPeers(getPrio func(PeerInfo) peerPriority) prioritizedPeers {
	return prioritizedPeers{om: btree.NewG(32, prioritizedLess), getPrio: getPrio}
}

func (me *prioritizedPeers) Each(f func(PeerInfo)) {
	me.om.Ascend(func(i prioritizedPeersItem) bool {
		f(i.p)
		return true
	})
}

func (me *prioritizedPeers) Len() int {
	if me == nil || me.om == nil {
		return 0
	}
	return me.om.Len()
}

func (me *prioritizedPeers) Add(p PeerInfo) bool {
	_, replaced := me.om.ReplaceOrInsert(newPrioritizedItem(me.getPrio(p), p))
	return replaced
}

func (me *prioritizedPeers) AddReturningReplacedPeer(p PeerInfo) (PeerInfo, bool) {
	item, replaced := me.om.ReplaceOrInsert(newPrioritizedItem(me.getPrio(p), p))
	return item.p, replaced
}

func (me *prioritizedPeers) DeleteMin() (prioritizedPeersItem, bool) {
	return me.om.DeleteMin()
}

func (me *prioritizedPeers) PopMax() PeerInfo {
	item, ok := me.om.DeleteMax()
	if !ok {
		panic("no peers")
	}
	return item.p
}
