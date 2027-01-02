package tv

import (
	"cmp"
	"context"
	"net"
	"net/netip"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"

	"golang.org/x/net/dns/dnsmessage"
	"golang.org/x/net/ipv4"

	"yoru/internal/netlist"
)

const (
	castService = "_googlecast._tcp.local."
	showsVideo  = 1
	looksFor    = 3 * time.Second
)

var mdnsGroup = &net.UDPAddr{IP: net.IPv4(224, 0, 0, 251), Port: 5353}

func Find(ctx context.Context, castWorks bool) []Device {
	ctx, cancel := context.WithTimeout(ctx, looksFor)
	defer cancel()
	var (
		mu  sync.Mutex
		all sync.WaitGroup
		got = map[string]Device{}
	)
	add := func(device Device) {
		mu.Lock()
		defer mu.Unlock()
		got[device.ID] = device
	}
	for _, home := range homes() {
		all.Go(func() { findCast(ctx, home, add) })
		all.Go(func() { findDLNA(ctx, home, add) })
	}
	all.Wait()
	devices := make([]Device, 0, len(got))
	for _, device := range got {
		devices = append(devices, device)
	}
	return tidy(devices, castWorks)
}

func tidy(devices []Device, castWorks bool) []Device {
	better, other := Cast, DLNA
	if !castWorks {
		better, other = DLNA, Cast
	}
	kept := map[string]bool{}
	for _, device := range devices {
		if device.Kind == better {
			kept[host(device.Address)] = true
		}
	}
	devices = slices.DeleteFunc(devices, func(device Device) bool {
		return device.Kind == other && kept[host(device.Address)]
	})
	slices.SortFunc(devices, func(a, b Device) int {
		return cmp.Or(cmp.Compare(strings.ToLower(a.Name), strings.ToLower(b.Name)), cmp.Compare(a.ID, b.ID))
	})
	return devices
}

func host(address string) string {
	name, _, err := net.SplitHostPort(address)
	if err != nil {
		return address
	}
	return name
}

func homes() []net.IP {
	cards, err := netlist.Cards()
	if err != nil {
		return nil
	}
	var all []net.IP
	for _, card := range cards {
		if card.Flags&net.FlagUp == 0 || card.Flags&net.FlagLoopback != 0 || card.Flags&net.FlagMulticast == 0 {
			continue
		}
		addrs, err := card.Addrs()
		if err != nil {
			continue
		}
		for _, addr := range addrs {
			if on, ok := addr.(*net.IPNet); ok && on.IP.To4() != nil && on.IP.IsPrivate() {
				all = append(all, on.IP.To4())
			}
		}
	}
	return all
}

func ask(ctx context.Context, home net.IP, to *net.UDPAddr, question []byte, heard func(net.IP, []byte)) {
	conn, err := net.ListenUDP("udp4", &net.UDPAddr{IP: home})
	if err != nil {
		return
	}
	defer conn.Close()
	stop := context.AfterFunc(ctx, func() { conn.SetReadDeadline(time.Now()) })
	defer stop()
	group := ipv4.NewPacketConn(conn)
	if card := cardWith(home); card != nil {
		group.SetMulticastInterface(card)
	}
	group.SetMulticastTTL(4)
	go func() {
		for _, wait := range []time.Duration{0, 400 * time.Millisecond, 900 * time.Millisecond} {
			select {
			case <-ctx.Done():
				return
			case <-time.After(wait):
				conn.WriteToUDP(question, to)
			}
		}
	}()
	packet := make([]byte, 9000)
	for {
		n, from, err := conn.ReadFromUDP(packet)
		if err != nil {
			return
		}
		if from.IP.IsPrivate() {
			heard(from.IP, packet[:n])
		}
	}
}

func cardWith(home net.IP) *net.Interface {
	cards, err := net.Interfaces()
	if err != nil {
		return nil
	}
	for _, card := range cards {
		addrs, _ := card.Addrs()
		for _, addr := range addrs {
			if on, ok := addr.(*net.IPNet); ok && on.IP.Equal(home) {
				return &card
			}
		}
	}
	return nil
}

func castQuestion() []byte {
	question := dnsmessage.Message{Questions: []dnsmessage.Question{{
		Name: dnsmessage.MustNewName(castService), Type: dnsmessage.TypePTR, Class: dnsmessage.ClassINET | 1<<15,
	}}}
	packed, _ := question.Pack()
	return packed
}

func findCast(ctx context.Context, home net.IP, add func(Device)) {
	ask(ctx, home, mdnsGroup, castQuestion(), func(from net.IP, packet []byte) {
		for _, device := range readCasts(from, packet) {
			add(device)
		}
	})
}

func readCasts(from net.IP, packet []byte) []Device {
	var message dnsmessage.Message
	if message.Unpack(packet) != nil || !message.Response {
		return nil
	}
	ports, texts := map[string]uint16{}, map[string]map[string]string{}
	for _, record := range slices.Concat(message.Answers, message.Additionals) {
		name := record.Header.Name.String()
		if !strings.HasSuffix(strings.ToLower(name), "."+castService) {
			continue
		}
		switch body := record.Body.(type) {
		case *dnsmessage.SRVResource:
			ports[name] = body.Port
		case *dnsmessage.TXTResource:
			facts := map[string]string{}
			for _, line := range body.TXT {
				key, value, _ := strings.Cut(line, "=")
				facts[key] = value
			}
			texts[name] = facts
		}
	}
	at, ok := netip.AddrFromSlice(from.To4())
	if !ok {
		return nil
	}
	var devices []Device
	for name, facts := range texts {
		port, known := ports[name]
		able, err := strconv.Atoi(facts["ca"])
		if !known || facts["id"] == "" || err == nil && able&showsVideo == 0 {
			continue
		}
		devices = append(devices, Device{
			ID: "cast-" + facts["id"], Name: cmp.Or(facts["fn"], facts["md"], "Chromecast"), Model: facts["md"],
			Kind: Cast, Address: netip.AddrPortFrom(at, port).String(),
		})
	}
	return devices
}
