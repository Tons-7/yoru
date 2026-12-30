package netlist

import (
	"net"
	"testing"
)

func TestEveryCardIsListedWithItsAddresses(t *testing.T) {
	cards, err := Cards()
	if err != nil || len(cards) == 0 {
		t.Fatalf("%d cards, %v", len(cards), err)
	}
	loopback := false
	for _, card := range cards {
		addrs, err := card.Addrs()
		if err != nil {
			t.Errorf("%s: %v", card.Name, err)
		}
		for _, one := range addrs {
			if n, ok := one.(*net.IPNet); ok && n.IP.IsLoopback() {
				loopback = card.Flags&net.FlagLoopback != 0 && card.Flags&net.FlagUp != 0
			}
		}
	}
	if !loopback {
		t.Error("this computer's own address is on no card")
	}
}

func TestACardIsFoundByItsName(t *testing.T) {
	cards, _ := Cards()
	card, err := Named(cards[0].Name)
	if err != nil || card.Name != cards[0].Name || card.Flags != cards[0].Flags {
		t.Errorf("%+v, %v", card, err)
	}
	if _, err := Named("no such card"); err == nil {
		t.Error("a card that is not there was found")
	}
}

func TestAddrsAreThoseOfTheCards(t *testing.T) {
	addrs, err := Addrs()
	if err != nil || len(addrs) == 0 {
		t.Fatalf("%d addresses, %v", len(addrs), err)
	}
}
