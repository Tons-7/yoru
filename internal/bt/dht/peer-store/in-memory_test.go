package peer_store

import (
	"net"
	"testing"

	"yoru/internal/bt/dht/krpc"
)

func TestPeersComeBackAsTheyWereAdded(t *testing.T) {
	var s InMemory
	ih := InfoHash{1}
	want := map[string]bool{}
	for _, na := range []krpc.NodeAddr{
		{IP: net.IPv4(192, 0, 2, 1).To4(), Port: 6881},
		{IP: net.IPv4(192, 0, 2, 1).To4(), Port: 6882},
		{IP: net.ParseIP("2001:db8::1"), Port: 6883},
	} {
		s.AddPeer(ih, na)
		s.AddPeer(ih, na)
		want[na.String()] = true
	}
	got := s.GetPeers(ih)
	if len(got) != len(want) {
		t.Fatalf("got %v, want %v", got, want)
	}
	for _, na := range got {
		if !want[na.String()] {
			t.Errorf("unexpected peer %v", na)
		}
	}
	if other := s.GetPeers(InfoHash{2}); len(other) != 0 {
		t.Errorf("another torrent has %v", other)
	}
}
