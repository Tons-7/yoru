package k_nearest_nodes

import (
	"net/netip"
	"testing"

	"yoru/internal/bt/dht/int160"
	"yoru/internal/bt/dht/krpc"
)

func elem(b byte) Elem {
	return Elem{Key: Key{ID: krpc.ID{b}, Addr: krpc.NodeAddrPort{AddrPort: netip.AddrPortFrom(netip.AddrFrom4([4]byte{192, 0, 2, b}), 1)}}, Data: b}
}

func TestOnlyTheNearestAreKept(t *testing.T) {
	set := New(int160.T{}, 2)
	for _, b := range []byte{9, 3, 7, 1} {
		set = set.Push(elem(b))
	}
	if !set.Full() || set.Len() != 2 {
		t.Fatalf("holds %d, want 2", set.Len())
	}
	if far := set.Farthest(); far.Data != byte(3) {
		t.Fatalf("farthest kept is %v, want 3", far.Data)
	}
	var got []any
	set.Range(func(e Elem) { got = append(got, e.Data) })
	if len(got) != 2 || got[0] != byte(1) || got[1] != byte(3) {
		t.Fatalf("kept %v, want 1 then 3", got)
	}

	before := set
	if after := set.Push(elem(8)); after.Len() != 2 || after.Farthest().Data != byte(3) {
		t.Fatal("a farther node replaced a nearer one")
	}
	if before.Len() != 2 {
		t.Fatal("pushing changed the set it was pushed to")
	}
}

func TestFarthestOfNothingPanics(t *testing.T) {
	defer func() {
		if recover() == nil {
			t.Fatal("no panic")
		}
	}()
	set := New(int160.T{}, 2)
	set.Farthest()
}
