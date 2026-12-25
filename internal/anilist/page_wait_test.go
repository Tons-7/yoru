package anilist

import (
	"errors"
	"net/http"
	"testing"
	"testing/synctest"
	"time"
)

func TestAPageDoesNotWaitMinutesForAniList(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		calls, hang, refuse := 0, true, false
		c := answering(func(r *http.Request) (*http.Response, error) {
			calls++
			if refuse {
				return nil, errors.New("no route")
			}
			if hang {
				<-r.Context().Done()
				return nil, r.Context().Err()
			}
			return reply(200, `{"data":{"n":2}}`), nil
		})
		c.SetArchive(newMemArchive())
		ask := func() (time.Duration, error) {
			page, _ := WithServed(t.Context())
			start := time.Now()
			err := c.Query(page, "query { n }", nil, nil)
			return time.Since(start), err
		}
		if took, err := ask(); !errors.Is(err, ErrDown) || took > pageLimit+time.Second || calls != 2 {
			t.Fatalf("first page: %v after %v and %d tries, want %v within %v", err, took, calls, ErrDown, pageLimit)
		}
		if took, err := ask(); !errors.Is(err, ErrDown) || took > pageTry || calls != 3 {
			t.Fatalf("while AniList is known to be down: %v after %v, %d tries in all; want one short try", err, took, calls)
		}
		hang = false
		if _, err := ask(); err != nil || c.isDown() {
			t.Fatalf("back again: %v, still down %v", err, c.isDown())
		}
		refuse, calls = true, 0
		if err := c.Query(t.Context(), "query { other }", nil, nil); err == nil || calls != maxRetries+1 {
			t.Errorf("work without a page gave up after %d tries (%v), want all of them", calls, err)
		}
	})
}
