package traversal

import (
	"context"
	"errors"
	"net/netip"
	"sync"
	"sync/atomic"

	"github.com/anacrolix/chansync"
	"github.com/anacrolix/chansync/events"

	"yoru/internal/bt/dht/containers"
	"yoru/internal/bt/dht/int160"
	k_nearest_nodes "yoru/internal/bt/dht/k-nearest-nodes"
	"yoru/internal/bt/dht/krpc"
	"yoru/internal/bt/dht/types"
)

const maxQueried = 1000

type QueryResult struct {
	ResponseFrom *krpc.NodeInfo
	ClosestData  any
	Nodes        []krpc.NodeInfo
	Nodes6       []krpc.NodeInfo
}

type OperationInput struct {
	Target     krpc.ID
	Alpha      int
	K          int
	DoQuery    func(context.Context, krpc.NodeAddr) QueryResult
	NodeFilter func(types.AddrMaybeId) bool
	DataFilter func(data any) bool
}

type defaultsAppliedOperationInput OperationInput

func Start(input OperationInput) *Operation {
	herp := defaultsAppliedOperationInput(input)
	if herp.Alpha == 0 {
		herp.Alpha = 3
	}
	if herp.K == 0 {
		herp.K = 8
	}
	if herp.NodeFilter == nil {
		herp.NodeFilter = func(types.AddrMaybeId) bool {
			return true
		}
	}
	if herp.DataFilter == nil {
		herp.DataFilter = func(_ any) bool {
			return true
		}
	}
	targetInt160 := herp.Target.Int160()
	op := &Operation{
		targetInt160: targetInt160,
		input:        herp,
		queried:      make(map[addrString]struct{}),
		closest:      k_nearest_nodes.New(targetInt160, herp.K),
		unqueried:    containers.NewAddrMaybeIdsByDistance(targetInt160),
	}
	go op.run()
	return op
}

type addrString string

type Operation struct {
	stats        Stats
	mu           sync.Mutex
	unqueried    containers.AddrMaybeIdsByDistance
	queried      map[addrString]struct{}
	closest      k_nearest_nodes.Type
	targetInt160 int160.T
	input        defaultsAppliedOperationInput
	outstanding  int
	cond         chansync.BroadcastCond
	stalled      chansync.LevelTrigger
	stopping     chansync.SetOnce
	stopped      chansync.SetOnce
}

func (op *Operation) Stats() *Stats {
	return &op.stats
}

func (op *Operation) Stop() {
	if op.stopping.Set() {
		go func() {
			defer op.stopped.Set()
			op.mu.Lock()
			defer op.mu.Unlock()
			for {
				if op.outstanding == 0 {
					break
				}
				cond := op.cond.Signaled()
				op.mu.Unlock()
				<-cond
				op.mu.Lock()
			}
		}()
	}
}

func (op *Operation) Stopped() events.Done {
	return op.stopped.Done()
}

func (op *Operation) Stopping() events.Done {
	return op.stopping.Done()
}

func (op *Operation) Stalled() events.Active {
	return op.stalled.Active()
}

func (op *Operation) addNodeLocked(n types.AddrMaybeId) (err error) {
	if _, ok := op.queried[addrString(n.Addr.String())]; ok {
		err = errors.New("already queried")
		return
	}
	if !op.input.NodeFilter(n) {
		err = errors.New("failed filter")
		return
	}
	op.unqueried.Add(n)
	op.cond.Broadcast()
	return nil
}

func (op *Operation) AddNode(n types.AddrMaybeId) (err error) {
	op.mu.Lock()
	defer op.mu.Unlock()
	return op.addNodeLocked(n)
}

func (op *Operation) AddNodes(nodes []types.AddrMaybeId) (added int) {
	op.mu.Lock()
	defer op.mu.Unlock()
	before := op.unqueried.Len()
	for _, n := range nodes {
		_ = op.addNodeLocked(n)
	}
	return op.unqueried.Len() - before
}

func (op *Operation) markQueried(addr krpc.NodeAddrPort) {
	op.queried[addrString(addr.String())] = struct{}{}
}

func (op *Operation) closestUnqueried() (ret types.AddrMaybeId) {
	return op.unqueried.Next()
}

func (op *Operation) popClosestUnqueried() types.AddrMaybeId {
	ret := op.closestUnqueried()
	op.unqueried.Delete(ret)
	return ret
}

func (op *Operation) haveQuery() bool {
	if op.unqueried.Len() == 0 || len(op.queried) >= maxQueried {
		return false
	}
	if !op.closest.Full() {
		return true
	}
	cu := op.closestUnqueried()
	if !cu.Id.Ok {
		return false
	}
	cuDist := cu.Id.Value.Distance(op.targetInt160)
	farDist := op.closest.Farthest().ID.Int160().Distance(op.targetInt160)
	return cuDist.Cmp(farDist) <= 0
}

func (op *Operation) run() {
	defer close(op.stalled.Signal())
	op.mu.Lock()
	defer op.mu.Unlock()
	for {
		if op.stopping.IsSet() {
			return
		}
		for op.outstanding < op.input.Alpha && op.haveQuery() {
			op.startQuery()
		}
		var stalled events.Signal
		if (!op.haveQuery() || op.input.Alpha == 0) && op.outstanding == 0 {
			stalled = op.stalled.Signal()
		}
		queryCondSignaled := op.cond.Signaled()
		op.mu.Unlock()
		select {
		case stalled <- struct{}{}:
		case <-op.stopping.Done():
		case <-queryCondSignaled:
		}
		op.mu.Lock()
	}
}

func (op *Operation) addClosest(node krpc.NodeInfo, data any) {
	var ami types.AddrMaybeId
	ami.FromNodeInfo(node)
	if !op.input.NodeFilter(ami) {
		return
	}
	if !op.input.DataFilter(data) {
		return
	}
	op.closest = op.closest.Push(k_nearest_nodes.Elem{
		Key:  node.ToNodeInfoAddrPort(),
		Data: data,
	})
}

func (op *Operation) Closest() *k_nearest_nodes.Type {
	return &op.closest
}

func (op *Operation) startQuery() {
	a := op.popClosestUnqueried()
	if _, ok := op.queried[addrString(a.Addr.String())]; ok {
		return
	}
	op.markQueried(a.Addr)
	op.outstanding++
	go func() {
		defer func() {
			op.mu.Lock()
			defer op.mu.Unlock()
			op.outstanding--
			op.cond.Broadcast()
		}()
		atomic.AddUint32(&op.stats.NumAddrsTried, 1)
		ctx, cancel := context.WithCancel(context.Background())
		go func() {
			select {
			case <-ctx.Done():
			case <-op.stopping.Done():
				cancel()
			}
		}()
		res := op.input.DoQuery(ctx, a.Addr.ToNodeAddr())
		cancel()
		if res.ResponseFrom != nil {
			func() {
				op.mu.Lock()
				defer op.mu.Unlock()
				atomic.AddUint32(&op.stats.NumResponses, 1)
				op.addClosest(*res.ResponseFrom, res.ClosestData)
			}()
		}
		op.AddNodes(replyNodes(a.Addr, res.Nodes))
		op.AddNodes(replyNodes(a.Addr, res.Nodes6))
	}()
}

const maxNodesPerReply = 8

func replyNodes(from krpc.NodeAddrPort, nodes []krpc.NodeInfo) []types.AddrMaybeId {
	local := !PublicAddr(from.Addr())
	all := types.AddrMaybeIdSliceFromNodeInfoSlice(nodes)
	kept := all[:0]
	for _, n := range all {
		if len(kept) == maxNodesPerReply {
			break
		}
		if local || PublicAddr(n.Addr.Addr()) {
			kept = append(kept, n)
		}
	}
	return kept
}

func PublicAddr(a netip.Addr) bool {
	a = a.Unmap()
	return a.IsGlobalUnicast() && !a.IsPrivate()
}
