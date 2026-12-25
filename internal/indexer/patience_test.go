package indexer

import (
	"context"
	"errors"
	"testing"
	"testing/synctest"
	"time"
)

type sourceAfter struct {
	name string
	wait time.Duration
	hash string
	err  error
}

func (s sourceAfter) Name() string { return s.name }

func (s sourceAfter) Search(context.Context, Query) ([]Torrent, error) {
	time.Sleep(s.wait)
	if s.err != nil {
		return nil, s.err
	}
	return []Torrent{{InfoHash: s.hash}}, nil
}

func searchTook(t *testing.T, ctx context.Context, m Multi, text string) (int, []error, time.Duration) {
	t.Helper()
	ctx, failures := CollectFailures(ctx)
	began := time.Now()
	got, err := m.Search(ctx, Query{Text: text})
	if err != nil {
		t.Fatal(err)
	}
	return len(got), failures.Errors(), time.Since(began)
}

func TestAHurriedSearchStopsWaitingForASilentSite(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		m := Multi{Sources: []Source{
			NewCached(sourceAfter{name: "fast", wait: time.Second, hash: "a"}),
			NewCached(sourceAfter{name: "dead", wait: 30 * time.Second, err: errors.New("down")}),
		}}
		n, failed, took := searchTook(t, Hurried(t.Context()), m, "one")
		if n != 1 || len(failed) != 1 || took != sitePatience {
			t.Fatalf("%d releases, failures %v after %s; want the fast site's one after %s", n, failed, took, sitePatience)
		}
		var timeout interface{ Timeout() bool }
		if !errors.As(failed[0], &timeout) || !timeout.Timeout() {
			t.Fatalf("%v is not told as a timeout", failed[0])
		}
		if n, _, took := searchTook(t, t.Context(), m, "two"); n != 1 || took != 30*time.Second {
			t.Fatalf("a patient search took %s, want it to wait for every site", took)
		}
		time.Sleep(time.Minute)
	})
}

func TestAHurriedSearchWaitsForASiteThatIsOnlyABitSlower(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		m := Multi{Sources: []Source{
			NewCached(sourceAfter{name: "fast", wait: time.Second, hash: "a"}),
			NewCached(sourceAfter{name: "slower", wait: 3 * time.Second, hash: "b"}),
		}}
		if n, failed, took := searchTook(t, Hurried(t.Context()), m, "one"); n != 2 || len(failed) != 0 || took != 3*time.Second {
			t.Fatalf("%d releases, failures %v after %s; want both after 3s", n, failed, took)
		}
	})
}

func TestASiteThatKeepsFailingIsWaitedForLess(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		dead := NewCached(sourceAfter{name: "dead", wait: 30 * time.Second, err: errors.New("down")})
		for range failuresToDoubt {
			dead.Search(t.Context(), Query{Text: "before"})
		}
		m := Multi{Sources: []Source{NewCached(sourceAfter{name: "fast", wait: 100 * time.Millisecond, hash: "a"}), dead}}
		if _, _, took := searchTook(t, Hurried(t.Context()), m, "one"); took != failingPatience {
			t.Fatalf("waited %s for a site that keeps failing, want %s", took, failingPatience)
		}
		time.Sleep(time.Minute)
		time.Sleep(doubtsForgotten)
		if _, _, took := searchTook(t, Hurried(t.Context()), m, "two"); took != sitePatience {
			t.Fatalf("waited %s after the trouble was long ago, want %s", took, sitePatience)
		}
		time.Sleep(time.Minute)
	})
}

func TestAHurriedSearchWaitsWhenNoSiteAnswered(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		m := Multi{Sources: []Source{
			NewCached(sourceAfter{name: "broken", err: errors.New("down")}),
			NewCached(sourceAfter{name: "slow", wait: 20 * time.Second, hash: "b"}),
		}}
		if n, _, took := searchTook(t, Hurried(t.Context()), m, "one"); n != 1 || took != 20*time.Second {
			t.Fatalf("%d releases after %s, want the slow site's one", n, took)
		}
	})
}
