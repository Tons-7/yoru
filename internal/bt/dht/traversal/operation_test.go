package traversal

import (
	"context"
	"encoding/binary"
	"net"
	"slices"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/stretchr/testify/require"

	"yoru/internal/bt/dht/int160"
	k_nearest_nodes "yoru/internal/bt/dht/k-nearest-nodes"
	"yoru/internal/bt/dht/krpc"
	"yoru/internal/bt/dht/types"
)

type fakeNode struct {
	info krpc.NodeInfo
	id   int160.T
}

func fakeGraph(n int) []fakeNode {
	nodes := make([]fakeNode, n)
	for i := range nodes {
		var id krpc.ID
		id[0], id[1] = byte(i*37), byte(i*101)
		nodes[i] = fakeNode{
			info: krpc.NodeInfo{ID: id, Addr: krpc.NodeAddr{IP: net.IPv4(127, 0, 1, byte(i+1)).To4(), Port: 7000}},
			id:   int160.FromByteArray(id),
		}
	}
	return nodes
}

func nearest(nodes []fakeNode, target int160.T, k int) []fakeNode {
	sorted := slices.Clone(nodes)
	slices.SortFunc(sorted, func(a, b fakeNode) int { return a.id.Distance(target).Cmp(b.id.Distance(target)) })
	return sorted[:min(k, len(sorted))]
}

func TestATraversalThatIsLedOnForeverEnds(t *testing.T) {
	var named atomic.Uint32
	node := func() krpc.NodeInfo {
		n := named.Add(1)
		var id krpc.ID
		binary.BigEndian.PutUint32(id[:], ^n)
		return krpc.NodeInfo{ID: id, Addr: krpc.NodeAddr{IP: net.IPv4(10, byte(n>>16), byte(n>>8), byte(n)).To4(), Port: 7000}}
	}
	op := Start(OperationInput{
		DoQuery: func(context.Context, krpc.NodeAddr) QueryResult {
			me := node()
			return QueryResult{ResponseFrom: &me, Nodes: []krpc.NodeInfo{node(), node(), node()}}
		},
	})
	op.AddNodes(types.AddrMaybeIdSliceFromNodeInfoSlice([]krpc.NodeInfo{node()}))
	select {
	case <-op.Stalled():
	case <-time.After(10 * time.Second):
		t.Error("the search never ends while each answer names closer nodes")
	}
	op.Stop()
	<-op.Stopped()
}

func TestAnAddressIsAskedOnce(t *testing.T) {
	var calls atomic.Int32
	op := Start(OperationInput{
		DoQuery: func(context.Context, krpc.NodeAddr) QueryResult {
			calls.Add(1)
			return QueryResult{}
		},
	})
	var listed []krpc.NodeInfo
	for i := range 8 {
		listed = append(listed, krpc.NodeInfo{ID: krpc.ID{byte(i + 1)}, Addr: krpc.NodeAddr{IP: net.IPv4(10, 0, 0, 1).To4(), Port: 7000}})
	}
	op.AddNodes(types.AddrMaybeIdSliceFromNodeInfoSlice(listed))
	<-op.Stalled()
	op.Stop()
	<-op.Stopped()
	require.Equal(t, int32(1), calls.Load())
}

func TestTraversalConverges(t *testing.T) {
	nodes := fakeGraph(50)
	byAddr := map[string]fakeNode{}
	for _, n := range nodes {
		byAddr[n.info.Addr.String()] = n
	}
	var target krpc.ID
	target[0] = 0x55
	targetID := int160.FromByteArray(target)

	var mu sync.Mutex
	asked := map[string]int{}
	var calls atomic.Int32
	op := Start(OperationInput{
		Target: target,
		K:      8,
		Alpha:  3,
		DoQuery: func(_ context.Context, addr krpc.NodeAddr) QueryResult {
			calls.Add(1)
			mu.Lock()
			asked[addr.String()]++
			mu.Unlock()
			me := byAddr[addr.String()]
			var replies []krpc.NodeInfo
			for _, n := range nearest(nodes, me.id, 8) {
				replies = append(replies, n.info)
			}
			return QueryResult{ResponseFrom: &me.info, Nodes: replies}
		},
	})
	var start []types.AddrMaybeId
	for _, n := range nodes[:3] {
		start = append(start, types.AddrMaybeIdSliceFromNodeInfoSlice([]krpc.NodeInfo{n.info})...)
	}
	op.AddNodes(start)

	select {
	case <-op.Stalled():
	case <-time.After(10 * time.Second):
		t.Fatal("the traversal never stalled")
	}
	op.Stop()
	<-op.Stopped()

	mu.Lock()
	defer mu.Unlock()
	for addr, n := range asked {
		require.Equal(t, 1, n, "%s was asked more than once", addr)
	}
	var want, got []string
	for _, n := range nearest(nodes, targetID, 8) {
		want = append(want, n.info.Addr.String())
	}
	op.Closest().Range(func(e k_nearest_nodes.Elem) {
		got = append(got, e.Addr.String())
	})
	slices.Sort(want)
	slices.Sort(got)
	require.Equal(t, want, got)
}
