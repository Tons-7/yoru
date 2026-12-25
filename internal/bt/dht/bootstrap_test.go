package dht

import (
	"context"
	"errors"
	"net"
	"strings"
	"testing"
	"testing/synctest"
	"time"

	"github.com/anacrolix/log"
	"github.com/stretchr/testify/require"
)

func TestStartingPointsAreLookedUpTogether(t *testing.T) {
	lookup := func(ctx context.Context, host string) ([]string, error) {
		wait, answer := time.Duration(0), []string{"192.0.2.3"}
		switch host {
		case "dead":
			return nil, errors.New("no such host")
		case "silent":
			<-ctx.Done()
			return nil, ctx.Err()
		case "a":
			wait, answer = 100*time.Millisecond, []string{"192.0.2.1", "192.0.2.2"}
		case "late":
			wait, answer = 5*time.Second, []string{"192.0.2.4"}
		}
		select {
		case <-time.After(wait):
			return answer, nil
		case <-ctx.Done():
			return nil, ctx.Err()
		}
	}
	for _, c := range []struct {
		names, want string
		took        time.Duration
	}{
		{"a:1 b:3 dead:4", "192.0.2.1:1 192.0.2.2:1 192.0.2.3:3", 100 * time.Millisecond},
		{"a:1 silent:2 b:3 late:5 dead:4", "192.0.2.1:1 192.0.2.2:1 192.0.2.3:3", lookupPatience},
		{"silent:2 late:5 dead:4", "192.0.2.4:5", 5 * time.Second},
		{"silent:2 dead:4", "", 15 * time.Second},
	} {
		synctest.Test(t, func(t *testing.T) {
			ctx, cancel := context.WithTimeout(t.Context(), 15*time.Second)
			defer cancel()
			start := time.Now()
			addrs, err := resolveHostPorts(ctx, lookup, strings.Fields(c.names))
			var got []string
			for _, a := range addrs {
				got = append(got, a.String())
			}
			require.Equal(t, c.want, strings.Join(got, " "))
			require.Equal(t, c.want == "", err != nil)
			require.Equal(t, c.took, time.Since(start), c.names)
		})
	}
}

func silentNodes(t *testing.T, s *Server, count int) {
	t.Helper()
	pc := mustListen("127.0.0.1:0")
	t.Cleanup(func() { pc.Close() })
	port := pc.LocalAddr().(*net.UDPAddr).Port
	for i := range count {
		id := s.table.randomIdForBucket(i % 40)
		s.table.addNode(&node{nodeKey: nodeKey{Addr: NewAddr(&net.UDPAddr{IP: net.IPv4(127, 0, 0, 1), Port: port}), Id: id}})
	}
}

func TestDeadSavedNodesDoNotKeepTheTableEmpty(t *testing.T) {
	start := func(from func() ([]Addr, error)) *Server {
		cfg := NewDefaultServerConfig()
		cfg.Conn = mustListen("127.0.0.1:0")
		cfg.NoSecurity = true
		cfg.StartingNodes = from
		cfg.QueryResendDelay = func() time.Duration { return 10 * time.Millisecond }
		cfg.Logger = log.Default.FilterLevel(log.Critical)
		s, err := NewServer(cfg)
		require.NoError(t, err)
		t.Cleanup(s.Close)
		return s
	}
	router := start(nil)
	s := start(addrResolver(router.Addr().String()))
	s.mu.Lock()
	silentNodes(t, s, 10)
	s.mu.Unlock()
	stats, err := s.Bootstrap()
	require.NoError(t, err)
	require.NotZero(t, stats.NumResponses, "the starting point was never asked")
	s.mu.RLock()
	defer s.mu.RUnlock()
	require.Equal(t, 1, s.numGoodNodes())
}

func TestAFullTableIsLeftAlone(t *testing.T) {
	s := newServer(t, log.Default)
	defer s.Close()
	s.mu.Lock()
	defer s.mu.Unlock()
	const last = 9
	b := &s.table.buckets[last]
	require.False(t, s.bucketIsFresh(last), "a small table still has to grow")
	b.lastRefreshed = time.Now()
	require.False(t, s.bucketIsFresh(last), "a small table still has to grow")
	for i := range last {
		for n := range s.table.K() {
			require.NoError(t, s.table.addNode(&node{
				nodeKey:         nodeKey{Addr: NewAddr(&net.UDPAddr{IP: net.IPv4(127, 0, 0, 1), Port: 1000*i + n + 1}), Id: s.table.randomIdForBucket(i)},
				lastGotResponse: time.Now(),
			}))
		}
	}
	require.True(t, s.bucketIsFresh(last))
	b.lastRefreshed = time.Now().Add(-bucketRefreshAfter)
	require.False(t, s.bucketIsFresh(last), "it was last searched 15 minutes ago")
	b.lastChanged = time.Now()
	require.True(t, s.bucketIsFresh(last))
}
