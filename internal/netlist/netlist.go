package netlist

import (
	"errors"
	"net"
)

type Card struct {
	Name  string
	Flags net.Flags
	Addrs func() ([]net.Addr, error)
}

var errNoCard = errors.New("no such network card")
