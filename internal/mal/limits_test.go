package mal

import (
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"strings"
	"testing"
	"testing/synctest"
	"time"
)

type roundTrip func(*http.Request) (*http.Response, error)

func (f roundTrip) RoundTrip(r *http.Request) (*http.Response, error) { return f(r) }

func answering(f roundTrip) *Client {
	c := New(slog.New(slog.DiscardHandler), WithAPI("http://mal.test"), WithoutRateLimit())
	c.http = &http.Client{Transport: f}
	c.SetToken(Token{Access: "acc", Expires: time.Now().Add(24 * time.Hour)})
	return c
}

func reply(status int, body string) *http.Response {
	return &http.Response{StatusCode: status, Header: http.Header{}, Body: io.NopCloser(strings.NewReader(body))}
}

func TestRateLimitedCallsWaitAsLongAsAsked(t *testing.T) {
	for name, c := range map[string]struct {
		after    string
		from, to time.Duration
	}{
		"as asked":       {"7", 7 * time.Second, 7 * time.Second},
		"capped":         {"3600", time.Minute, time.Minute},
		"not said":       {"", time.Second, time.Second},
		"a date instead": {"Wed, 02 Dec 2026 07:28:00 GMT", time.Second, time.Second},
	} {
		synctest.Test(t, func(t *testing.T) {
			calls := 0
			client := answering(func(*http.Request) (*http.Response, error) {
				if calls++; calls == 1 {
					res := reply(http.StatusTooManyRequests, "")
					res.Header.Set("Retry-After", c.after)
					return res, nil
				}
				return reply(200, `{"id":1,"name":"tony"}`), nil
			})
			start := time.Now()
			v, err := client.Viewer(t.Context())
			if err != nil || v.Name != "tony" || calls != 2 {
				t.Errorf("%s: %+v, %v after %d calls", name, v, err, calls)
			}
			if took := time.Since(start); took < c.from || took > c.to {
				t.Errorf("%s: waited %v", name, took)
			}
		})
	}
	synctest.Test(t, func(t *testing.T) {
		client := answering(func(*http.Request) (*http.Response, error) { return reply(http.StatusTooManyRequests, ""), nil })
		if _, err := client.Viewer(t.Context()); err == nil || !strings.Contains(err.Error(), "429") || !Unreachable(err) {
			t.Errorf("rate limited throughout: %v", err)
		}
	})
}

func TestAListCutShortIsAnError(t *testing.T) {
	page := func(id int, next string) string {
		return fmt.Sprintf(`{"data":[{"node":{"id":%d},"list_status":{"status":"watching"}}],"paging":{"next":%q}}`, id, next)
	}
	for name, c := range map[string]struct {
		second      *http.Response
		calls, want int
	}{
		"the second page refused": {reply(http.StatusNotFound, `{"error":"not_found"}`), 2, 1},
		"never ending":            {nil, maxPages, maxPages},
	} {
		synctest.Test(t, func(t *testing.T) {
			calls := 0
			client := answering(func(*http.Request) (*http.Response, error) {
				if calls++; calls == 2 && c.second != nil {
					return c.second, nil
				}
				return reply(200, page(calls, fmt.Sprintf("http://mal.test/next?offset=%d", calls*1000))), nil
			})
			got, err := client.List(t.Context())
			if err == nil || len(got) != c.want || calls != c.calls {
				t.Errorf("%s: %d entries, %v after %d calls", name, len(got), err, calls)
			}
		})
	}
}

func TestAnErrorPageIsQuotedShort(t *testing.T) {
	err := decodeError(http.StatusForbidden, []byte("  <html>"+strings.Repeat("x", 400)+"</html>\n"))
	if got := err.Error(); got != "mal: HTTP 403: <html>"+strings.Repeat("x", 194) {
		t.Errorf("%d: %q", len(got), got)
	}
	if got := decodeError(http.StatusBadGateway, nil).Error(); got != "mal: HTTP 502" {
		t.Errorf("an empty answer: %q", got)
	}
	if got := decodeError(http.StatusBadRequest, []byte(`{"error":"invalid_request","message":"bad id"}`)).Error(); got != "mal: HTTP 400: invalid_request: bad id" {
		t.Errorf("%q", got)
	}
}
