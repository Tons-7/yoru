//go:build !android

package netlist

import "net"

func Cards() ([]Card, error) {
	ifaces, err := net.Interfaces()
	if err != nil {
		return nil, err
	}
	cards := make([]Card, len(ifaces))
	for i := range ifaces {
		cards[i] = Card{Name: ifaces[i].Name, Flags: ifaces[i].Flags, Addrs: ifaces[i].Addrs}
	}
	return cards, nil
}

func Named(name string) (Card, error) {
	iface, err := net.InterfaceByName(name)
	if err != nil {
		return Card{}, errNoCard
	}
	return Card{Name: iface.Name, Flags: iface.Flags, Addrs: iface.Addrs}, nil
}

func Addrs() ([]net.Addr, error) { return net.InterfaceAddrs() }
