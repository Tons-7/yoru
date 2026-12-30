package netlist

/*
#include <ifaddrs.h>
#include <net/if.h>
#include <netinet/in.h>
*/
import "C"

import (
	"net"
	"slices"
	"unsafe"
)

var flagNames = []struct {
	system C.uint
	ours   net.Flags
}{
	{C.IFF_UP, net.FlagUp},
	{C.IFF_BROADCAST, net.FlagBroadcast},
	{C.IFF_LOOPBACK, net.FlagLoopback},
	{C.IFF_POINTOPOINT, net.FlagPointToPoint},
	{C.IFF_MULTICAST, net.FlagMulticast},
	{C.IFF_RUNNING, net.FlagRunning},
}

type found struct {
	name  string
	flags net.Flags
	addrs []net.Addr
}

func look() ([]*found, error) {
	var first *C.struct_ifaddrs
	if failed, err := C.getifaddrs(&first); failed != 0 {
		return nil, err
	}
	defer C.freeifaddrs(first)
	var all []*found
	for at := first; at != nil; at = at.ifa_next {
		name := C.GoString(at.ifa_name)
		i := slices.IndexFunc(all, func(one *found) bool { return one.name == name })
		if i < 0 {
			i = len(all)
			all = append(all, &found{name: name})
		}
		for _, flag := range flagNames {
			if at.ifa_flags&flag.system != 0 {
				all[i].flags |= flag.ours
			}
		}
		if ip, mask := bytesOf(at.ifa_addr), bytesOf(at.ifa_netmask); ip != nil && len(ip) == len(mask) {
			all[i].addrs = append(all[i].addrs, &net.IPNet{IP: ip, Mask: net.IPMask(mask)})
		}
	}
	return all, nil
}

func bytesOf(address *C.struct_sockaddr) net.IP {
	if address == nil {
		return nil
	}
	switch address.sa_family {
	case C.AF_INET:
		v4 := (*C.struct_sockaddr_in)(unsafe.Pointer(address))
		return C.GoBytes(unsafe.Pointer(&v4.sin_addr), net.IPv4len)
	case C.AF_INET6:
		v6 := (*C.struct_sockaddr_in6)(unsafe.Pointer(address))
		return C.GoBytes(unsafe.Pointer(&v6.sin6_addr), net.IPv6len)
	}
	return nil
}

func Cards() ([]Card, error) {
	all, err := look()
	if err != nil {
		return nil, err
	}
	cards := make([]Card, len(all))
	for i, one := range all {
		cards[i] = Card{Name: one.name, Flags: one.flags, Addrs: func() ([]net.Addr, error) { return one.addrs, nil }}
	}
	return cards, nil
}

func Named(name string) (Card, error) {
	cards, err := Cards()
	if err != nil {
		return Card{}, err
	}
	for _, card := range cards {
		if card.Name == name {
			return card, nil
		}
	}
	return Card{}, errNoCard
}

func Addrs() ([]net.Addr, error) {
	all, err := look()
	if err != nil {
		return nil, err
	}
	var addrs []net.Addr
	for _, one := range all {
		addrs = append(addrs, one.addrs...)
	}
	return addrs, nil
}
