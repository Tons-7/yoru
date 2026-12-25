package anilist

import (
	"context"
	"encoding/base64"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"testing/synctest"
	"time"

	"golang.org/x/time/rate"
)

type asked struct {
	signedIn bool
	ids      []int
}

func byIDs(t *testing.T, visible, public []int) (*Client, func() []asked) {
	t.Helper()
	var mu sync.Mutex
	var got []asked
	c := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		var req struct {
			Variables struct {
				IDs []int `json:"ids"`
			} `json:"variables"`
		}
		decode(t, r, &req)
		signedIn := r.Header.Get("Authorization") != ""
		mu.Lock()
		got = append(got, asked{signedIn, req.Variables.IDs})
		mu.Unlock()
		have := public
		if signedIn {
			have = visible
		}
		var media []string
		for _, id := range req.Variables.IDs {
			if slices.Contains(have, id) {
				media = append(media, fmt.Sprintf(`{"id":%d}`, id))
			}
		}
		fmt.Fprintf(w, `{"data":{"Page":{"media":[%s]}}}`, strings.Join(media, ","))
	})
	c.SetToken("t")
	return c, func() []asked {
		mu.Lock()
		defer mu.Unlock()
		out := got
		got = nil
		return out
	}
}

func idsOf(media []Media) []int {
	out := make([]int, 0, len(media))
	for _, m := range media {
		out = append(out, m.ID)
	}
	slices.Sort(out)
	return out
}

func TestOnlyTheIDsAnAccountCannotSeeAreAskedAgain(t *testing.T) {
	c, sent := byIDs(t, []int{1, 2, 3}, []int{1, 2, 3, 4})
	media, err := c.MediaByIDs(t.Context(), []int{1, 2, 3, 4, 5})
	if err != nil || !slices.Equal(idsOf(media), []int{1, 2, 3, 4}) {
		t.Fatalf("%v, %v", idsOf(media), err)
	}
	if got := sent(); len(got) != 2 || !got[0].signedIn || got[1].signedIn || !slices.Equal(got[1].ids, []int{4, 5}) {
		t.Fatalf("asked %+v, want the batch and then the two hidden ones", got)
	}
	media, err = c.MediaByIDs(t.Context(), []int{2, 5})
	if err != nil || !slices.Equal(idsOf(media), []int{2}) {
		t.Fatalf("%v, %v", idsOf(media), err)
	}
	if got := sent(); len(got) != 1 {
		t.Errorf("a deleted id cost another %d requests", len(got)-1)
	}
	if media, _ := c.MediaByIDs(t.Context(), []int{4}); !slices.Equal(idsOf(media), []int{4}) {
		t.Error("a title hidden from the account was taken as deleted")
	}
}

func TestABatchIsCutToWhatAniListTakes(t *testing.T) {
	many := make([]int, 60)
	for i := range many {
		many[i] = i + 1
	}
	c, sent := byIDs(t, many, many)
	if media, err := c.MediaByIDs(t.Context(), many); err != nil || len(media) != 50 {
		t.Errorf("%d shows, %v", len(media), err)
	}
	if got := sent(); len(got) != 1 || len(got[0].ids) != 50 {
		t.Errorf("asked %+v", got)
	}
	if _, err := c.Relations(t.Context(), many); err != nil {
		t.Fatal(err)
	}
	if got := sent(); len(got) != 1 || len(got[0].ids) != 25 {
		t.Errorf("relations asked %+v", got)
	}
	if _, err := c.MediaByIDs(t.Context(), nil); err != nil || len(sent()) != 0 {
		t.Error("nothing asked for still went to AniList")
	}
}

const notFound = `{"errors":[{"message":"Not Found.","status":404}]}`

func hiddenFromAccount(t *testing.T, public string) *Client {
	t.Helper()
	c := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("Authorization") != "" {
			io.WriteString(w, notFound)
			return
		}
		io.WriteString(w, public)
	})
	c.SetToken("t")
	return c
}

func TestStreamingEpisodesOfATitleHiddenFromTheAccount(t *testing.T) {
	c := hiddenFromAccount(t, `{"data":{"Media":{"streamingEpisodes":[{"title":"Episode 1","thumbnail":"t.jpg"}]}}}`)
	eps, err := c.StreamingEpisodes(t.Context(), 7)
	if err != nil || len(eps) != 1 || eps[0].Thumbnail != "t.jpg" {
		t.Errorf("%+v, %v", eps, err)
	}
	eps, err = hiddenFromAccount(t, notFound).StreamingEpisodes(t.Context(), 7)
	if errs, ok := errors.AsType[Errors](err); !ok || !errs.NotFound() || eps != nil {
		t.Errorf("gone for everyone: %+v, %v", eps, err)
	}
}

func TestIDForMalWhenAniListHasNone(t *testing.T) {
	for name, c := range map[string]struct {
		body string
		want int
		fail bool
	}{
		"found":     {`{"data":{"Media":{"id":5}}}`, 5, false},
		"no entry":  {notFound, 0, false},
		"null":      {`{"data":{"Media":null}}`, 0, false},
		"a refusal": {`{"errors":[{"message":"Bad request","status":400}]}`, 0, true},
	} {
		client := testClient(t, func(w http.ResponseWriter, _ *http.Request) { io.WriteString(w, c.body) })
		if id, err := client.IDForMal(t.Context(), 9); id != c.want || (err != nil) != c.fail {
			t.Errorf("%s: %d, %v", name, id, err)
		}
	}
	for body, want := range map[string]int{`{"data":{"Media":{"id":6}}}`: 6, notFound: 0} {
		if id, err := hiddenFromAccount(t, body).IDForMal(t.Context(), 9); id != want || err != nil {
			t.Errorf("hidden from the account: %d, %v, want %d", id, err, want)
		}
	}
}

func TestCheckingANewLoginNeverFallsBackToNobody(t *testing.T) {
	var anonymous atomic.Int32
	c := testClient(t, func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("Authorization") == "" {
			anonymous.Add(1)
			io.WriteString(w, `{"data":{"Viewer":{"id":1,"name":"nobody"}}}`)
			return
		}
		io.WriteString(w, `{"errors":[{"status":401,"message":"Invalid token"}]}`)
	})
	c.SetToken("kept")
	v, err := c.ViewerWith(t.Context(), "pasted")
	if errs, ok := errors.AsType[Errors](err); !ok || !errs.Unauthorized() || v.ID != 0 {
		t.Errorf("a refused login gave %+v, %v", v, err)
	}
	if n := anonymous.Load(); n != 0 {
		t.Errorf("%d requests went out signed out", n)
	}
	if c.loginRefused("kept") || c.loginRefused("pasted") {
		t.Error("checking a pasted login marked one as refused")
	}
}

func TestPastedTokenForms(t *testing.T) {
	jwt := func(claims string) string {
		return "h." + base64.RawURLEncoding.EncodeToString([]byte(claims)) + ".s"
	}
	past := jwt(fmt.Sprintf(`{"exp":%d}`, time.Now().Add(-time.Hour).Unix()))
	soon := jwt(fmt.Sprintf(`{"exp":%d}`, time.Now().Add(time.Hour).Unix()))
	year := 365 * 24 * 3600
	for name, c := range map[string]struct {
		pasted, want string
		from, to     int
	}{
		"bare":                  {"abc", "abc", year, year},
		"with space around":     {"  abc\r\n", "abc", year, year},
		"address":               {"https://anilist.co/x#access_token=abc&token_type=Bearer", "abc", year, year},
		"address with no token": {"https://anilist.co/x#error=denied", "", 0, 0},
		"space inside":          {"abc def", "", 0, 0},
		"line break inside":     {"abc\ndef", "", 0, 0},
		"empty":                 {"   ", "", 0, 0},
		"still valid":           {soon, soon, 3500, 3600},
		"already expired":       {past, past, -3700, -3500},
		"unreadable claims":     {"a.!.c", "a.!.c", year, year},
		"no expiry":             {jwt(`{}`), jwt(`{}`), year, year},
	} {
		got, ok := PastedToken(c.pasted)
		if ok != (c.want != "") || got.AccessToken != c.want || got.ExpiresIn < c.from || got.ExpiresIn > c.to {
			t.Errorf("%s: %+v %v", name, got, ok)
		}
		if ok && c.to < 0 && !got.ExpiresAt().Before(time.Now()) {
			t.Errorf("%s: expires %v", name, got.ExpiresAt())
		}
	}
}

type roundTrip func(*http.Request) (*http.Response, error)

func (f roundTrip) RoundTrip(r *http.Request) (*http.Response, error) { return f(r) }

func answering(f roundTrip) *Client {
	return &Client{
		http: &http.Client{Transport: f}, endpoint: "http://anilist.test", cache: newResponseCache(),
		limiter: rate.NewLimiter(rate.Inf, 1), log: slog.New(slog.DiscardHandler),
	}
}

func reply(status int, body string) *http.Response {
	return &http.Response{StatusCode: status, Header: http.Header{}, Body: io.NopCloser(strings.NewReader(body))}
}

func TestRateLimitedTooOftenSaysSo(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		calls := 0
		c := answering(func(*http.Request) (*http.Response, error) {
			calls++
			res := reply(http.StatusTooManyRequests, "")
			res.Header.Set("Retry-After", "20")
			return res, nil
		})
		start := time.Now()
		err := c.Query(t.Context(), "query { n }", nil, nil)
		if err == nil || !strings.Contains(err.Error(), "rate limited after 3 attempts") || !Down(err) {
			t.Fatalf("%v (down %v)", err, Down(err))
		}
		if took := time.Since(start); calls != 4 || took < time.Minute || took > 70*time.Second {
			t.Errorf("%d calls over %v", calls, took)
		}
	})
}

func TestDownTellsAnOutageFromARefusal(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		ask := func(ctx context.Context, status int, body string, err error) error {
			return answering(func(*http.Request) (*http.Response, error) {
				if err != nil {
					return nil, err
				}
				return reply(status, body), nil
			}).Query(ctx, "query { n }", nil, nil)
		}
		for name, err := range map[string]error{
			"no network":   ask(t.Context(), 0, "", errors.New("no such host")),
			"a proxy page": ask(t.Context(), 502, "<html>", nil),
			"switched off": ask(t.Context(), 403, `{"errors":[{"message":"disabled","status":403}]}`, nil),
		} {
			if !Down(err) {
				t.Errorf("%s does not count as down: %v", name, err)
			}
		}
		left, leave := context.WithCancel(t.Context())
		leave()
		for name, err := range map[string]error{
			"nothing wrong":  nil,
			"not found":      ask(t.Context(), 404, `{"errors":[{"message":"Not Found.","status":404}]}`, nil),
			"the asker left": ask(left, 0, "", errors.New("no such host")),
			"no match":       ErrNoMatch,
		} {
			if Down(err) {
				t.Errorf("%s counts as down: %v", name, err)
			}
		}
	})
}

func metered(allowance int) *Client {
	var mu sync.Mutex
	var began time.Time
	var used int
	c := answering(func(*http.Request) (*http.Response, error) {
		mu.Lock()
		defer mu.Unlock()
		if began.IsZero() || time.Since(began) >= time.Minute {
			began, used = time.Now(), 0
		}
		if used++; used > allowance {
			res := reply(http.StatusTooManyRequests, "")
			res.Header.Set("Retry-After", "60")
			return res, nil
		}
		res := reply(200, `{"data":{}}`)
		res.Header.Set("X-RateLimit-Remaining", fmt.Sprint(allowance-used))
		return res, nil
	})
	c.limiter = rate.NewLimiter(rate.Every(time.Minute/requestsPerMinute), burst)
	return c
}

func TestWorkBehindLeavesPartOfTheAllowance(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		c := metered(30)
		done := make(chan error, 1)
		go func() {
			for i := range 40 {
				if err := c.Query(Background(t.Context()), fmt.Sprintf("query { n%d }", i), nil, nil); err != nil {
					done <- err
					return
				}
			}
			done <- nil
		}()
		start := time.Now()
		for i := range 30 {
			time.Sleep(4 * time.Second)
			asked := time.Now()
			if err := c.Query(t.Context(), fmt.Sprintf("query { person%d }", i), nil, nil); err != nil {
				t.Fatal(err)
			}
			if took := time.Since(asked); took > 4*time.Second {
				t.Errorf("a person's request at %v waited %v", asked.Sub(start), took)
			}
		}
		if err := <-done; err != nil {
			t.Fatal(err)
		}
		if took := time.Since(start); took > 4*time.Minute {
			t.Errorf("the work behind took %v", took)
		}
	})
}

func TestAnEmptyAllowanceWaitsOnlyForItsMinuteToEnd(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		c := metered(30)
		start := time.Now()
		for i := range 31 {
			if err := c.Query(t.Context(), fmt.Sprintf("query { n%d }", i), nil, nil); err != nil {
				t.Fatal(err)
			}
		}
		if took := time.Since(start); took < time.Minute || took > 63*time.Second {
			t.Errorf("31 requests took %v, want the next minute and no more", took)
		}
	})
}

func oldAnswer(c *Client, query string, n int) *memArchive {
	archive := newMemArchive()
	archive.at = time.Now().Add(-time.Hour)
	archive.saved[archiveKey([]byte(`{"query":"`+query+`","variables":null}`), "")] = fmt.Appendf(nil, `{"n":%d}`, n)
	c.SetArchive(archive)
	return archive
}

func TestLiveFirstAsksBeforeTheSavedCopy(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		down := false
		c := answering(func(*http.Request) (*http.Response, error) {
			if down {
				return nil, errors.New("no route")
			}
			return reply(200, `{"data":{"n":2}}`), nil
		})
		oldAnswer(c, "query { n }", 1)
		ask := func(ctx context.Context) (int, *Served, error) {
			page, served := WithServed(ctx)
			var out struct{ N int }
			err := c.Query(page, "query { n }", nil, &out)
			return out.N, served, err
		}
		n, served, err := ask(LiveFirst(t.Context()))
		if live, saved := served.Result(); err != nil || n != 2 || !live || !saved.IsZero() || served.Refreshing() {
			t.Fatalf("live first: %d %v", n, err)
		}
		synctest.Wait()
		c.cache = newResponseCache()
		down = true
		n, served, err = ask(LiveFirst(t.Context()))
		if _, saved := served.Result(); err != nil || n != 2 || saved.IsZero() {
			t.Fatalf("live first with AniList down: %d %v, want the copy just saved", n, err)
		}
	})
}

func TestARefreshBehindThatReachesNoOneMarksAniListDown(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		calls := 0
		c := answering(func(*http.Request) (*http.Response, error) {
			calls++
			return nil, errors.New("no route")
		})
		oldAnswer(c, "query { n }", 1)
		page, served := WithServed(t.Context())
		var out struct{ N int }
		if err := c.Query(page, "query { n }", nil, &out); err != nil || out.N != 1 || !served.Refreshing() {
			t.Fatalf("%d %v", out.N, err)
		}
		time.Sleep(10 * time.Second)
		synctest.Wait()
		if calls != maxRetries+1 || !c.isDown() {
			t.Fatalf("%d calls, down %v", calls, c.isDown())
		}
		page, served = WithServed(t.Context())
		err := c.Query(page, "query { n }", nil, &out)
		if _, saved := served.Result(); err != nil || out.N != 1 || saved.IsZero() || served.Refreshing() || calls != maxRetries+1 {
			t.Errorf("while it is down: %d %v, %d calls", out.N, err, calls)
		}
	})
}

func TestARefreshBehindIsGivenUpAfterAWhile(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		calls := 0
		c := answering(func(r *http.Request) (*http.Response, error) {
			calls++
			res := reply(http.StatusTooManyRequests, "")
			res.Header.Set("Retry-After", "121")
			return res, nil
		})
		oldAnswer(c, "query { n }", 1)
		ask := func() {
			page, _ := WithServed(t.Context())
			var out struct{ N int }
			if err := c.Query(page, "query { n }", nil, &out); err != nil || out.N != 1 {
				t.Fatalf("%d %v", out.N, err)
			}
		}
		ask()
		time.Sleep(refreshWait - time.Second)
		ask()
		synctest.Wait()
		if calls != 1 {
			t.Fatalf("%d refreshes at once", calls)
		}
		time.Sleep(2 * time.Second)
		synctest.Wait()
		if c.isDown() {
			t.Error("a refresh given up marked AniList as down")
		}
		ask()
		time.Sleep(time.Second)
		synctest.Wait()
		if calls != 2 {
			t.Errorf("%d refreshes, want another after the first was given up", calls)
		}
		time.Sleep(refreshWait)
	})
}
