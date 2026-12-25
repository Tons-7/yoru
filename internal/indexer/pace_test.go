package indexer

import (
	"context"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync"
	"testing"
	"testing/synctest"
	"time"

	"golang.org/x/time/rate"
)

func TestAPersonsSearchGoesBeforeYorusOwn(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		p := &pace{limiter: rate.NewLimiter(rate.Every(2*time.Second), 1)}
		var mu sync.Mutex
		var order []string
		var wg sync.WaitGroup
		ask := func(ctx context.Context, who string) {
			wg.Go(func() {
				if err := p.turn(ctx); err != nil {
					t.Error(err)
				}
				mu.Lock()
				order = append(order, who)
				mu.Unlock()
			})
		}
		for range 6 {
			ask(Background(t.Context()), "own")
		}
		synctest.Wait()
		time.Sleep(time.Second)
		started := time.Now()
		ask(t.Context(), "person")
		ask(t.Context(), "person")
		wg.Wait()
		if len(order) != 8 || order[1] != "person" || order[2] != "person" {
			t.Errorf("answered in the order %v; the person should be next", order)
		}
		if took := time.Since(started); took > 14*time.Second {
			t.Errorf("the searches Yoru does itself took %s more", took)
		}
	})
}

func TestAPersonDoesNotJoinASearchThatGivesWay(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		inner := &slowSource{release: make(chan struct{})}
		c := NewCached(inner)
		var wg sync.WaitGroup
		wg.Go(func() { c.Search(Background(t.Context()), Query{Text: "Frieren 01"}) })
		synctest.Wait()
		wg.Go(func() { c.Search(t.Context(), Query{Text: "Frieren 01"}) })
		synctest.Wait()
		if n := inner.started.Load(); n != 2 {
			t.Errorf("%d searches out; the person waits behind Yoru's own", n)
		}
		close(inner.release)
		wg.Wait()
	})
}

func TestTokyoToshoIsLeftAloneWhenItAsksForARest(t *testing.T) {
	calls := 0
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		calls++
		w.WriteHeader(http.StatusServiceUnavailable)
	}))
	defer srv.Close()
	site := NewTokyoTosho(srv.URL, WithTokyoToshoDelay(time.Nanosecond))
	for range 3 {
		if _, err := site.Search(t.Context(), Query{Text: "frieren"}); err == nil || !strings.HasPrefix(err.Error(), "HTTP 503") {
			t.Fatalf("err = %v, want a 503", err)
		}
	}
	if calls != 1 {
		t.Errorf("asked the site %d times while it wanted a rest", calls)
	}
}

type emptySource struct{ calls int }

func (e *emptySource) Name() string { return "empty" }
func (e *emptySource) Search(context.Context, Query) ([]Torrent, error) {
	e.calls++
	return nil, nil
}

func TestAnEmptyAnswerIsAskedAgainSoon(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		empty, full := &emptySource{}, &countingSource{}
		a, b := NewCached(empty), NewCached(full)
		q := Query{Text: "Frieren 05"}
		for _, wait := range []time.Duration{0, 20 * time.Second, 20 * time.Second} {
			time.Sleep(wait)
			a.Search(t.Context(), q)
			b.Search(t.Context(), q)
		}
		if empty.calls != 2 || full.calls != 1 {
			t.Errorf("asked %d times after nothing was found and %d times after something was, want 2 and 1", empty.calls, full.calls)
		}
	})
}
