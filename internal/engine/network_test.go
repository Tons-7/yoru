package engine

import (
	"context"
	"io"
	"log/slog"
	"net"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"golang.org/x/net/dns/dnsmessage"

	"yoru/internal/bt"
	"yoru/internal/torrent"
)

func TestKeepsTheBoundAddress(t *testing.T) {
	v4, v6, temp := net.ParseIP("10.2.0.2").To4(), net.ParseIP("2001:db8::2"), net.ParseIP("2001:db8::99")
	bound := bindAddrs{v4: v4, v6: v6}
	for _, c := range []struct {
		now  bindAddrs
		want bool
	}{
		{bindAddrs{v4: v4, v6: temp, all: []net.IP{v4, temp, v6}}, true},
		{bindAddrs{v4: v4, v6: v6}, true},
		{bindAddrs{v4: v4, v6: temp, all: []net.IP{v4, temp}}, false},
		{bindAddrs{v4: net.ParseIP("10.2.0.3").To4(), v6: v6, all: []net.IP{v6}}, false},
	} {
		if got := c.now.keeps(bound); got != c.want {
			t.Errorf("%v keeps %v: %v, want %v", c.now.all, bound, got, c.want)
		}
	}
	only6 := bindAddrs{v6: v6}
	if (bindAddrs{v4: v4, v6: v6}).keeps(only6) {
		t.Error("an IPv4 address that came later is never used")
	}
	if !only6.keeps(only6) || !(bindAddrs{v4: v4, v6: v6}).keeps(bindAddrs{v4: v4}) {
		t.Error("a network that did not lose or gain IPv4 restarts the engine")
	}
}

func TestAnIPv4AddressThatIsNotReadyIsTriedAgain(t *testing.T) {
	if pc, err := net.ListenPacket("udp6", "[::1]:0"); err != nil {
		t.Skip("no IPv6 here")
	} else {
		pc.Close()
	}
	e, err := New(Options{CacheDir: t.TempDir(), SessionDir: t.TempDir()}, slog.New(slog.DiscardHandler))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(e.Stop)
	v4 := net.IPv4(192, 0, 2, 7).To4()
	e.resolve = func(string) (bindAddrs, error) { return bindAddrs{v4: v4, v6: net.IPv6loopback}, nil }
	e.configure = func(cfg *bt.ClientConfig) { cfg.NoDHT, cfg.DisableTrackers = true, true }
	e.mu.Lock()
	e.limits.Adapter = "vpn"
	e.mu.Unlock()
	bound := func() net.IP {
		e.mu.Lock()
		defer e.mu.Unlock()
		return e.bound.v4
	}
	for try := range maxV4Retries {
		e.rebind("test")
		if got := bound(); got != nil {
			t.Fatalf("try %d: counts %v as bound though nothing listens on it", try+1, got)
		}
	}
	e.rebind("test")
	if bound() == nil {
		t.Fatal("an address that never works restarts the engine for ever")
	}
}

func TestASilentDNSServerIsPassedOver(t *testing.T) {
	port, _ := fakeDNS(t, net.IPv4(10, 9, 8, 7))
	quiet, err := net.ListenPacket("udp4", "127.0.0.3:"+port)
	if err != nil {
		t.Skip(err)
	}
	defer quiet.Close()
	old := dnsPort
	dnsPort = port
	t.Cleanup(func() { dnsPort = old })
	res := bindAddrs{v4: net.IPv4(127, 0, 0, 2).To4(), dns: []net.IP{net.IPv4(127, 0, 0, 3).To4(), net.IPv4(127, 0, 0, 1).To4()}}.resolver()
	ctx, cancel := context.WithTimeout(context.Background(), 25*time.Second)
	defer cancel()
	if ips, err := res.LookupHost(ctx, "tracker.example"); err != nil || len(ips) != 1 || ips[0] != "10.9.8.7" {
		t.Fatalf("lookup = %v, %v", ips, err)
	}
	began := time.Now()
	if _, err := res.LookupHost(ctx, "other.example"); err != nil || time.Since(began) > 2*time.Second {
		t.Fatalf("the next lookup asked the silent server first (%s, %v)", time.Since(began), err)
	}
}

func TestLookupsFollowTheNetworksNewDNS(t *testing.T) {
	port, _ := fakeDNS(t, net.IPv4(10, 9, 8, 7))
	oldPort, oldServers, oldEvery := dnsPort, serversOf, dnsReadEvery
	dnsPort, dnsReadEvery = port, 0
	t.Cleanup(func() { dnsPort, serversOf, dnsReadEvery = oldPort, oldServers, oldEvery })
	var now []net.IP
	serversOf = func(string) []net.IP { return now }
	res := bindAddrs{adapter: "vpn", v4: net.IPv4(127, 0, 0, 2).To4(), dns: []net.IP{net.IPv4(127, 0, 0, 3).To4()}}.servers()
	if got := res(); len(got) != 1 || !got[0].Equal(net.IPv4(127, 0, 0, 3)) {
		t.Errorf("with no servers listed for a moment it asks %v", got)
	}
	now = []net.IP{net.IPv4(127, 0, 0, 1).To4()}
	if got := res(); len(got) != 1 || !got[0].Equal(now[0]) {
		t.Errorf("after a reconnect it still asks %v", got)
	}
}

func TestANetworkWhoseDNSComesLateIsUsed(t *testing.T) {
	was, servers := networkEvery, serversOf
	networkEvery = 50 * time.Millisecond
	var ready atomic.Bool
	serversOf = func(string) []net.IP {
		if ready.Load() {
			return []net.IP{net.IPv4(127, 0, 0, 1).To4()}
		}
		return nil
	}
	e, err := New(Options{CacheDir: t.TempDir(), SessionDir: t.TempDir()}, slog.New(slog.DiscardHandler))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		e.Stop()
		time.Sleep(4 * networkEvery)
		networkEvery, serversOf = was, servers
	})
	e.configure = quietConfig
	e.resolve = func(string) (bindAddrs, error) { return bindAddrs{v4: net.IPv4(127, 0, 0, 2).To4()}, nil }
	e.mu.Lock()
	e.limits.Adapter = "vpn"
	e.mu.Unlock()
	if err := e.Ensure(context.Background()); err != nil {
		t.Fatal(err)
	}
	ready.Store(true)
	eventually(t, "the network's own DNS servers", func() bool {
		e.mu.Lock()
		defer e.mu.Unlock()
		return len(e.bound.dns) == 1
	})
}

func fakeDNS(t *testing.T, answer net.IP) (port string, from <-chan net.Addr) {
	pc, err := net.ListenPacket("udp4", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { pc.Close() })
	seen := make(chan net.Addr, 256)
	go func() {
		buf := make([]byte, 1500)
		for {
			n, addr, err := pc.ReadFrom(buf)
			if err != nil {
				return
			}
			var p dnsmessage.Parser
			h, err := p.Start(buf[:n])
			if err != nil {
				continue
			}
			q, err := p.Question()
			if err != nil {
				continue
			}
			select {
			case seen <- addr:
			default:
			}
			b := dnsmessage.NewBuilder(nil, dnsmessage.Header{ID: h.ID, Response: true, RecursionAvailable: true})
			b.StartQuestions()
			b.Question(q)
			b.StartAnswers()
			if q.Type == dnsmessage.TypeA {
				hdr := dnsmessage.ResourceHeader{Name: q.Name, Class: dnsmessage.ClassINET, TTL: 60}
				b.AResource(hdr, dnsmessage.AResource{A: [4]byte(answer.To4())})
			}
			if msg, err := b.Finish(); err == nil {
				pc.WriteTo(msg, addr)
			}
		}
	}()
	_, port, _ = net.SplitHostPort(pc.LocalAddr().String())
	return port, seen
}

func TestBoundLookupsAskTheNetworksDNS(t *testing.T) {
	port, from := fakeDNS(t, net.IPv4(10, 9, 8, 7))
	old := dnsPort
	dnsPort = port
	t.Cleanup(func() { dnsPort = old })

	vpn := bindAddrs{v4: net.IPv4(127, 0, 0, 2).To4(), dns: []net.IP{net.IPv4(127, 0, 0, 1).To4()}}
	cfg := bt.NewDefaultClientConfig()
	applyBinding(cfg, vpn)
	if cfg.TrackerResolver == nil {
		t.Fatal("no resolver for UDP trackers")
	}
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	ips, err := cfg.TrackerResolver.LookupHost(ctx, "tracker.example")
	if err != nil || len(ips) != 1 || ips[0] != "10.9.8.7" {
		t.Fatalf("lookup = %v, %v", ips, err)
	}
	nodes, err := cfg.DhtStartingNodes()
	if err != nil || len(nodes) == 0 {
		t.Fatalf("DHT routers = %v, %v", nodes, err)
	}
	for len(from) > 0 {
		if a := <-from; !hostIP(a).Equal(vpn.v4) {
			t.Fatalf("a query left from %v, not the chosen network's address", a)
		}
	}

	cfg = bt.NewDefaultClientConfig()
	applyBinding(cfg, bindAddrs{v4: vpn.v4})
	if cfg.TrackerResolver != nil {
		t.Error("a resolver was set without DNS servers to ask")
	}
}

func TestUnstartedEngineLeftAlone(t *testing.T) {
	was := networkEvery
	networkEvery = 20 * time.Millisecond
	t.Cleanup(func() { networkEvery = was })
	e, err := New(Options{CacheDir: t.TempDir(), SessionDir: t.TempDir()}, slog.New(slog.NewTextHandler(io.Discard, nil)))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(e.Stop)
	e.resolve = func(string) (bindAddrs, error) { return bindAddrs{v4: net.IPv4(127, 0, 0, 2).To4()}, nil }
	e.SetLimits(torrent.Limits{Upload: torrent.UploadWhileDownloading, Adapter: "vpn"})
	time.Sleep(200 * time.Millisecond)
	e.mu.Lock()
	started := e.cl != nil
	e.mu.Unlock()
	if started {
		t.Error("the network watcher started the client")
	}
	if n := e.Network(); n.Waiting {
		t.Errorf("network = %+v; nothing is waiting", n)
	}
}

func TestAnAdapterChosenDuringTheStartIsUsedAtOnce(t *testing.T) {
	for _, c := range []struct{ from, to, address string }{{"", "vpn", "127.0.0.2"}, {"vpn", "", ""}} {
		e, err := New(Options{CacheDir: t.TempDir(), SessionDir: t.TempDir()}, slog.New(slog.DiscardHandler))
		if err != nil {
			t.Fatal(err)
		}
		t.Cleanup(e.Stop)
		e.resolve = func(string) (bindAddrs, error) { return bindAddrs{v4: net.IPv4(127, 0, 0, 2).To4()}, nil }
		e.SetLimits(torrent.Limits{Adapter: c.from})
		starts := 0
		e.configure = func(cfg *bt.ClientConfig) {
			quietConfig(cfg)
			if starts++; starts == 1 {
				e.SetLimits(torrent.Limits{Adapter: c.to})
			}
		}
		if err := e.Ensure(t.Context()); err != nil {
			t.Fatal(err)
		}
		e.mu.Lock()
		bound := e.bound
		e.mu.Unlock()
		if bound.adapter != c.to || bound.String() != c.address || starts != 2 {
			t.Errorf("from %q to %q: bound to %q %q after %d starts", c.from, c.to, bound.adapter, bound.String(), starts)
		}
	}
}

func TestKeptToAnAdapter(t *testing.T) {
	was := networkEvery
	networkEvery = 100 * time.Millisecond
	t.Cleanup(func() { networkEvery = was })

	mi, seeds, seeders := bigFileSeeders(t, 16<<20, 256<<10, 2<<20)
	var useful atomic.Int64
	var up atomic.Bool
	up.Store(true)
	vpn := bindAddrs{v4: net.IPv4(127, 0, 0, 2).To4()}
	e, id := seedEngine(t, mi, seeds, nil, func(cfg *bt.ClientConfig) {
		cfg.Callbacks.ReceivedUsefulData = append(cfg.Callbacks.ReceivedUsefulData, func(ev bt.ReceivedUsefulDataEvent) {
			useful.Add(int64(len(ev.Message.Piece)))
		})
	}, func(e *Engine) {
		e.resolve = func(name string) (bindAddrs, error) {
			if name != "vpn" || !up.Load() {
				return bindAddrs{}, errNoAdapter
			}
			return vpn, nil
		}
		e.SetLimits(torrent.Limits{Upload: torrent.UploadWhileDownloading, Adapter: "vpn"})
	})
	until := func(what string, within time.Duration, ok func() bool) {
		t.Helper()
		for end := time.Now().Add(within); !ok(); time.Sleep(50 * time.Millisecond) {
			if time.Now().After(end) {
				t.Fatalf("waited %s for %s", within, what)
			}
		}
	}
	seeding, _ := seeders[0].Torrent(mi.HashInfoBytes())
	peersFrom := func() (hosts []string) {
		for _, pc := range seeding.PeerConns() {
			host, _, _ := net.SplitHostPort(pc.RemoteAddr.String())
			hosts = append(hosts, host)
		}
		return
	}

	until("the download to start", 10*time.Second, func() bool { return useful.Load() > 1<<20 })
	for _, host := range peersFrom() {
		if host != "127.0.0.2" {
			t.Errorf("the seeder sees a connection from %s; want only the chosen network's 127.0.0.2", host)
		}
	}
	if n := e.Network(); n.Adapter != "vpn" || n.Address != "127.0.0.2" || n.Waiting {
		t.Errorf("network = %+v", n)
	}

	up.Store(false)
	until("torrents to wait for the network", 3*time.Second, func() bool { return e.Network().Waiting })
	until("the seeder to lose us", 3*time.Second, func() bool { return len(peersFrom()) == 0 })
	before := useful.Load()
	time.Sleep(1500 * time.Millisecond)
	if got := useful.Load() - before; got != 0 {
		t.Errorf("%d bytes arrived with the chosen network down", got)
	}
	if hosts := peersFrom(); len(hosts) != 0 {
		t.Errorf("connected with the chosen network down, from %v", hosts)
	}
	if _, err := e.Client().List(context.Background()); err == nil || !strings.Contains(err.Error(), "waiting for vpn") {
		t.Errorf("listing while down: %v, want it to say torrents wait for vpn", err)
	}

	up.Store(true)
	until("the client to come back", 3*time.Second, func() bool { return !e.Network().Waiting })
	until("the episode to finish", 30*time.Second, func() bool {
		en, err := e.entryByID(id)
		return err == nil && en.t.Info() != nil && en.t.BytesMissing() == 0
	})
	for _, host := range peersFrom() {
		if host != "127.0.0.2" {
			t.Errorf("after coming back the seeder sees %s", host)
		}
	}
}

func TestNetworkChangeRedialsAtOnce(t *testing.T) {
	was, group, addrs, route := networkEvery, regroupAfter, localAddrs, routeSource
	networkEvery, regroupAfter = 100*time.Millisecond, time.Minute
	var machine atomic.Pointer[map[string]bool]
	set := func(ips ...string) {
		m := map[string]bool{}
		for _, ip := range ips {
			m[ip] = true
		}
		machine.Store(&m)
	}
	set("127.0.0.1", "10.9.9.9")
	localAddrs = func() map[string]bool { return *machine.Load() }
	routeSource = func(net.IP) net.IP {
		if (*machine.Load())["127.0.0.1"] {
			return net.IPv4(127, 0, 0, 1)
		}
		return nil
	}
	t.Cleanup(func() { networkEvery, regroupAfter, localAddrs, routeSource = was, group, addrs, route })

	mi, seeds, _ := bigFileSeeders(t, 16<<20, 256<<10, 1<<20)
	var useful atomic.Int64
	e, id := seedEngine(t, mi, seeds, nil, func(cfg *bt.ClientConfig) {
		cfg.Callbacks.ReceivedUsefulData = append(cfg.Callbacks.ReceivedUsefulData, func(ev bt.ReceivedUsefulDataEvent) {
			useful.Add(int64(len(ev.Message.Piece)))
		})
	})
	en, err := e.entryByID(id)
	if err != nil {
		t.Fatal(err)
	}
	until := func(what string, within time.Duration, ok func() bool) {
		t.Helper()
		for end := time.Now().Add(within); !ok(); time.Sleep(50 * time.Millisecond) {
			if time.Now().After(end) {
				t.Fatalf("waited %s for %s", within, what)
			}
		}
	}
	until("the download to start", 10*time.Second, func() bool { return useful.Load() > 1<<20 })
	until("the peer to be remembered", 3*time.Second, func() bool {
		e.mu.Lock()
		defer e.mu.Unlock()
		return len(e.known[en.t.InfoHash()]) > 0
	})

	set("10.9.9.9")
	quiet := func() bool {
		before := useful.Load()
		time.Sleep(400 * time.Millisecond)
		return useful.Load() == before
	}
	until("the connections on the old address to go", 3*time.Second, quiet)
	stopped := useful.Load()

	set("10.9.9.9", "127.0.0.1")
	until("the download to carry on", 3*time.Second, func() bool { return useful.Load() > stopped+(256<<10) })
}

func TestUnrelatedAddressChangeLeavesPeersAlone(t *testing.T) {
	mi, seeds, _ := bigFileSeeders(t, 16<<20, 256<<10, 1<<20)
	e, id := seedEngine(t, mi, seeds, nil, func(*bt.ClientConfig) {})
	en, err := e.entryByID(id)
	if err != nil {
		t.Fatal(err)
	}
	for end := time.Now().Add(10 * time.Second); len(en.t.PeerConns()) == 0; time.Sleep(50 * time.Millisecond) {
		if time.Now().After(end) {
			t.Fatal("no connection to the seeder")
		}
	}
	if n := e.dropDead(map[string]bool{"10.9.9.9": true}, map[string]bool{"10.1.1.1": true}); n != 0 {
		t.Errorf("dropped %d connections that the change did not touch", n)
	}
}
