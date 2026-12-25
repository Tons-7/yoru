package krpc

import (
	"cmp"
	"net"
	"net/netip"
)

type NodeAddrPort struct {
	netip.AddrPort
}

func (me NodeAddrPort) ToNodeAddr() NodeAddr {
	return NodeAddr{me.Addr().AsSlice(), int(me.Port())}
}

func (me NodeAddrPort) UDP() *net.UDPAddr {
	return &net.UDPAddr{
		IP:   me.Addr().AsSlice(),
		Port: int(me.Port()),
	}
}

func (me NodeAddrPort) IP() net.IP {
	return me.Addr().AsSlice()
}

func (l NodeAddrPort) Compare(r NodeAddrPort) int {
	return cmp.Or(
		l.Addr().Compare(r.Addr()),
		cmp.Compare(l.Port(), r.Port()),
	)
}
