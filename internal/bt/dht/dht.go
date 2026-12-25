package dht

import (
	"context"
	_ "crypto/sha1"
	"errors"
	"net"
	"slices"
	"sync"
	"sync/atomic"
	"time"

	"github.com/anacrolix/log"
	"golang.org/x/time/rate"
	"yoru/internal/bt/metainfo"

	"yoru/internal/bt/dht/krpc"
	peer_store "yoru/internal/bt/dht/peer-store"
	"yoru/internal/bt/dht/transactions"
)

func defaultQueryResendDelay() time.Duration {
	return 2 * time.Second
}

type transactionKey = transactions.Key

type StartingNodesGetter func() ([]Addr, error)

type ServerConfig struct {
	NodeId      krpc.ID
	Conn        net.PacketConn
	Passive     bool
	WaitToReply bool

	StartingNodes StartingNodesGetter
	NoSecurity    bool
	PublicIP      net.IP

	OnQuery          func(query *krpc.Msg, source net.Addr) (propagate bool)
	OnAnnouncePeer   func(infoHash metainfo.Hash, ip net.IP, port int, portOk bool)
	QueryResendDelay func() time.Duration
	PeerStore        peer_store.Interface

	Logger log.Logger

	DefaultWant []krpc.Want

	SendLimiter *rate.Limiter
}

type ServerStats struct {
	GoodNodes                             int
	Nodes                                 int
	OutstandingTransactions               int
	SuccessfulOutboundAnnouncePeerQueries int64
	BadNodes                              uint
	OutboundQueriesAttempted              int64
}

type Peer = krpc.NodeAddr

var DefaultGlobalBootstrapHostPorts = []string{
	"router.utorrent.com:6881",
	"router.bittorrent.com:6881",
	"dht.transmissionbt.com:6881",
	"dht.aelitis.com:6881",
	"router.silotis.us:6881",
	"dht.libtorrent.org:25401",
	"router.bittorrent.cloud:42069",
}

func GlobalBootstrapAddrs() ([]Addr, error) {
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	return ResolveHostPortsVia(ctx, net.DefaultResolver, DefaultGlobalBootstrapHostPorts)
}

func ResolveHostPortsVia(ctx context.Context, r *net.Resolver, hostPorts []string) ([]Addr, error) {
	return resolveHostPorts(ctx, r.LookupHost, hostPorts)
}

const lookupPatience = 3 * time.Second

func resolveHostPorts(
	ctx context.Context, lookup func(context.Context, string) ([]string, error), hostPorts []string,
) (addrs []Addr, err error) {
	ctx, cancel := context.WithCancel(ctx)
	defer cancel()
	start := time.Now()
	var answered atomic.Bool
	late := time.AfterFunc(lookupPatience, func() {
		if answered.Load() {
			cancel()
		}
	})
	defer late.Stop()
	found := make([][]Addr, len(hostPorts))
	var wg sync.WaitGroup
	for i, s := range hostPorts {
		host, port, err := net.SplitHostPort(s)
		if err != nil {
			panic(err)
		}
		wg.Go(func() {
			hostAddrs, err := lookup(ctx, host)
			if err != nil {
				return
			}
			answered.Store(true)
			if time.Since(start) >= lookupPatience {
				cancel()
			}
			for _, a := range hostAddrs {
				ua, err := net.ResolveUDPAddr("udp", net.JoinHostPort(a, port))
				if err != nil {
					log.Printf("error resolving %q: %v", a, err)
					continue
				}
				found[i] = append(found[i], NewAddr(ua))
			}
		})
	}
	wg.Wait()
	addrs = slices.Concat(found...)
	if len(addrs) == 0 {
		err = errors.New("nothing resolved")
	}
	return
}

func RandomNodeID() (id krpc.ID) {
	return krpc.RandomNodeID()
}
