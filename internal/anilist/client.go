package anilist

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"strconv"
	"strings"
	"sync"
	"time"

	"golang.org/x/time/rate"
)

const (
	Endpoint = "https://graphql.anilist.co"

	Referer = "https://anilist.co/"

	requestsPerMinute = 30
	burst             = 5
	maxRetries        = 3
)

type Client struct {
	http    *http.Client
	limiter *rate.Limiter
	log     *slog.Logger

	tokenMu   sync.RWMutex
	token     string
	endpoint  string
	oauthBase string

	cache  *responseCache
	totals totals

	mu          sync.Mutex
	pausedUntil time.Time
	downUntil   time.Time
	unanswered  bool
	archive     Archive

	left   int
	resets time.Time

	refusedToken string
	refusedAt    time.Time

	notFound missingIDs
	gone     missingIDs
}

const refusedFor = 10 * time.Minute

func (c *Client) noteRefused(token string) {
	c.mu.Lock()
	c.refusedToken, c.refusedAt = token, time.Now()
	c.mu.Unlock()
}

func (c *Client) loginRefused(token string) bool {
	c.mu.Lock()
	defer c.mu.Unlock()
	return token != "" && token == c.refusedToken && time.Since(c.refusedAt) < refusedFor
}

type Option func(*Client)

func WithEndpoint(url string) Option {
	return func(c *Client) { c.endpoint = url }
}

func WithoutRateLimit() Option {
	return func(c *Client) { c.limiter = rate.NewLimiter(rate.Inf, 1) }
}

func New(log *slog.Logger, opts ...Option) *Client {
	c := &Client{
		http:      &http.Client{Timeout: 30 * time.Second},
		limiter:   rate.NewLimiter(rate.Every(time.Minute/requestsPerMinute), burst),
		log:       log,
		endpoint:  Endpoint,
		oauthBase: OAuthBase,
		cache:     newResponseCache(),
	}
	for _, opt := range opts {
		opt(c)
	}
	return c
}

func (c *Client) SetToken(token string) {
	c.tokenMu.Lock()
	c.token = token
	c.tokenMu.Unlock()
}

func (c *Client) bearer() string {
	c.tokenMu.RLock()
	defer c.tokenMu.RUnlock()
	return c.token
}

func (c *Client) Authenticated() bool { return c.bearer() != "" }

type anonymousKey struct{}

type tokenKey struct{}

func (c *Client) bearerFor(ctx context.Context) string {
	if ctx.Value(anonymousKey{}) != nil {
		return ""
	}
	if token, ok := ctx.Value(tokenKey{}).(string); ok {
		return token
	}
	return c.bearer()
}

type GraphQLError struct {
	Message    string              `json:"message"`
	Status     int                 `json:"status"`
	Validation map[string][]string `json:"validation"`
}

type Errors []GraphQLError

func (e Errors) Error() string {
	msgs := make([]string, len(e))
	for i, err := range e {
		msgs[i] = err.Message
	}
	return "anilist: " + strings.Join(msgs, "; ")
}

func (e Errors) Unauthorized() bool {
	for _, err := range e {
		if err.Status == 401 || (err.Status == 400 && strings.Contains(err.Message, "Invalid token")) {
			return true
		}
	}
	return false
}

type response struct {
	Data   json.RawMessage `json:"data"`
	Errors Errors          `json:"errors"`
}

func (c *Client) queryAnonymous(ctx context.Context, query string, vars map[string]any, out any) error {
	if c.bearer() == "" {
		return errors.New("anilist: already anonymous")
	}

	return c.Query(context.WithValue(ctx, anonymousKey{}, true), query, vars, out)
}

func (c *Client) Query(ctx context.Context, query string, vars map[string]any, out any) error {

	token := c.bearer()
	public := token != "" && !isMutation(query) && ctx.Value(anonymousKey{}) == nil && ctx.Value(tokenKey{}) == nil
	triedAnonymous := false
	if public && c.loginRefused(token) {
		err := c.queryAnonymous(ctx, query, vars, out)
		if err == nil {
			return nil
		}
		if errs, refused := errors.AsType[Errors](err); !refused || !errs.Unauthorized() && !unreachable(ctx, err) {
			return err
		}
		triedAnonymous = true
	}
	err := c.query(ctx, query, vars, out)
	if errs, ok := errors.AsType[Errors](err); ok && errs.Unauthorized() && public {
		c.noteRefused(token)
		if !triedAnonymous {
			anon := c.queryAnonymous(ctx, query, vars, out)
			if anon == nil {
				return nil
			}
			if errs, ok := errors.AsType[Errors](anon); ok && !errs.Unauthorized() && !unreachable(ctx, anon) {
				return anon
			}
		}
	}
	return err
}

func (c *Client) query(ctx context.Context, query string, vars map[string]any, out any) error {
	body, err := json.Marshal(map[string]any{"query": query, "variables": vars})
	if err != nil {
		return err
	}

	if c.cache == nil || isMutation(query) {
		return c.execute(ctx, body, out)
	}

	key := cacheKey(body, c.bearerFor(ctx))
	if ctx.Value(freshKey{}) == nil {
		if data, ok := c.cache.get(key); ok {
			c.noteKept(ctx)
			return decodeInto(data, out)
		}
	}

	saved := archiveKey(body, c.bearerFor(ctx))

	if c.isDown() && c.fromArchive(ctx, saved, out) {
		return nil
	}
	if c.savedFirst(ctx, body, key, saved, out) {
		return nil
	}

	f, mine := c.cache.enter(key)
	if !mine {
		select {
		case <-f.wait:
		case <-ctx.Done():
			return ctx.Err()
		}
		if data, ok := c.cache.get(key); ok {
			servedFrom(ctx).noteLive()
			return decodeInto(data, out)
		}
		if c.isDown() && c.fromArchive(ctx, saved, out) {
			return nil
		}
		if err := c.cache.failure(f); err != nil && !errors.Is(err, context.Canceled) && !errors.Is(err, context.DeadlineExceeded) {
			return err
		}
		return c.fetch(ctx, body, key, saved, out)
	}
	err = c.fetch(ctx, body, key, saved, out)
	c.cache.done(key, f, err)
	return err
}

const (
	refreshWait = 2 * time.Minute
	behindTry   = 15 * time.Second
	behindHangs = 2
)

type behindKey struct{}

type freshKey struct{}

func Fresh(ctx context.Context) context.Context {
	return context.WithValue(ctx, freshKey{}, true)
}

type liveFirstKey struct{}

func LiveFirst(ctx context.Context) context.Context {
	return context.WithValue(ctx, liveFirstKey{}, true)
}

func (c *Client) savedFirst(ctx context.Context, body []byte, key, saved string, out any) bool {
	served, archive := servedFrom(ctx), c.archiver()
	if served == nil || archive == nil || !keepsAnswers(ctx) || ctx.Value(liveFirstKey{}) != nil || c.cache.refused(key) {
		return false
	}
	data, at, ok := archive.LoadAnswer(ctx, saved)
	if !ok || decodeInto(data, out) != nil {
		return false
	}
	if expires, age := at.Add(cacheTTL), time.Since(at); age > -time.Minute && age < cacheTTL {
		c.cache.putUntil(key, data, expires)
		c.noteKept(ctx)
		return true
	}
	served.noteRefreshing()
	f, mine := c.cache.enter(key)
	if !mine {
		return true
	}
	behind, cancel := context.WithTimeout(context.WithValue(Background(context.WithoutCancel(ctx)), behindKey{}, true), refreshWait)
	go func() {
		defer cancel()
		defer c.cache.done(key, f, nil)
		var fresh json.RawMessage
		if err := c.execute(behind, body, &fresh); err != nil {
			switch _, refused := errors.AsType[Errors](err); {
			case behind.Err() != nil || errors.Is(err, ErrBusy):
			case unreachable(behind, err):
				c.markDown()
			case refused:
				c.cache.noteFailed(key)
			}
			c.log.Debug("refresh a saved anilist answer", "err", err)
			return
		}
		c.markUp()
		c.cache.put(key, fresh)
		if err := archive.SaveAnswer(behind, saved, fresh); err != nil {
			c.log.Debug("save anilist answer", "err", err)
		}
	}()
	return true
}

func (c *Client) fetch(ctx context.Context, body []byte, key, saved string, out any) error {
	var data json.RawMessage
	if err := c.execute(forPage(ctx), body, &data); err != nil {
		if !unreachable(ctx, err) {
			return err
		}
		c.markDown()
		if c.fromArchive(ctx, saved, out) {
			c.log.Warn("anilist unreachable, answering from the saved copy", "err", err)
			return nil
		}
		return fmt.Errorf("%w: %w", ErrDown, err)
	}
	c.markUp()
	c.cache.put(key, data)

	if served := servedFrom(ctx); served != nil {
		served.noteLive()
		if archive := c.archiver(); archive != nil && keepsAnswers(ctx) {
			go func() {
				if err := archive.SaveAnswer(context.WithoutCancel(ctx), saved, data); err != nil {
					c.log.Debug("save anilist answer", "err", err)
				}
			}()
		}
	}
	return decodeInto(data, out)
}

func (c *Client) QueryFresh(ctx context.Context, query string, vars map[string]any, out any) error {
	body, err := json.Marshal(map[string]any{"query": query, "variables": vars})
	if err != nil {
		return err
	}
	return c.execute(ctx, body, out)
}

func decodeInto(data []byte, out any) error {
	if out == nil {
		return nil
	}
	return json.Unmarshal(data, out)
}

func (c *Client) execute(ctx context.Context, body []byte, out any) error {
	return c.run(ctx, body, out, true)
}

func (c *Client) MutateOnce(ctx context.Context, query string, vars map[string]any, out any) error {
	body, err := json.Marshal(map[string]any{"query": query, "variables": vars})
	if err != nil {
		return err
	}
	return c.run(ctx, body, out, false)
}

type backgroundKey struct{}

func Background(ctx context.Context) context.Context {
	return context.WithValue(ctx, backgroundKey{}, true)
}

func (c *Client) Yield(ctx context.Context) error { return c.yield(Background(ctx)) }

const yieldMax = 30 * time.Second

func (c *Client) yield(ctx context.Context) error {
	if ctx.Value(backgroundKey{}) == nil || c.limiter.Limit() == rate.Inf {
		return nil
	}
	deadline := time.Now().Add(yieldMax)
	for c.limiter.Tokens() < countReserve && time.Now().Before(deadline) {
		select {
		case <-ctx.Done():
			return ctx.Err()
		case <-time.After(500 * time.Millisecond):
		}
	}
	if wait := c.quotaLow(); wait > 0 {
		select {
		case <-ctx.Done():
			return ctx.Err()
		case <-time.After(wait):
		}
	}
	return nil
}

const (
	quotaWindow  = time.Minute
	quotaReserve = 10
)

func (c *Client) noteQuota(left int) {
	if left < 0 {
		return
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	now := time.Now()
	if left > c.left+burst || !now.Before(c.resets) {
		c.resets = now.Add(quotaWindow)
	}
	c.left = left
}

func (c *Client) quotaLow() time.Duration {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.left > quotaReserve {
		return 0
	}
	return time.Until(c.resets)
}

func (c *Client) untilReset(res *http.Response) time.Duration {
	c.mu.Lock()
	known := time.Until(c.resets)
	c.mu.Unlock()
	if res.Header.Get("Retry-After") == "" && res.Header.Get("X-RateLimit-Reset") == "" && known > 0 {
		return known + 500*time.Millisecond
	}
	return retryAfter(res)
}

func (c *Client) run(ctx context.Context, body []byte, out any, repeatable bool) error {
	page, spent := ctx.Value(pageKey{}) != nil, time.Duration(0)
	behind, hangs := ctx.Value(behindKey{}) != nil, 0
	again := func(attempt int) bool {
		return attempt < maxRetries && hangs < behindHangs && (!page || !c.isDown() && spent+backoff(attempt) < pageLimit)
	}
	pause := func(attempt int) {
		spent += backoff(attempt)
		c.sleep(ctx, backoff(attempt))
	}
	for attempt := 0; ; attempt++ {
		if err := c.yield(ctx); err != nil {
			return err
		}
		if err := c.limiter.Wait(ctx); err != nil {
			if ctx.Err() != nil {
				return err
			}
			return fmt.Errorf("%w: %v", ErrBusy, err)
		}
		if err := c.awaitPause(ctx); err != nil {
			return err
		}

		try, cancel := ctx, context.CancelFunc(func() {})
		switch {
		case page:
			try, cancel = context.WithTimeout(ctx, min(pageTry, pageLimit-spent))
		case behind:
			try, cancel = context.WithTimeout(ctx, behindTry)
		}
		asked := time.Now()
		res, raw, err := c.post(try, body)
		cancel()
		spent += time.Since(asked)
		if err != nil {
			if behind && errors.Is(err, context.DeadlineExceeded) {
				hangs++
			}
			if repeatable && again(attempt) {
				pause(attempt)
				continue
			}
			if ctx.Err() != nil {
				return err
			}
			return fmt.Errorf("%w: %w", ErrUnreachable, err)
		}

		c.noteQuota(remaining(res))
		switch {
		case res.StatusCode == http.StatusTooManyRequests:
			wait := retryAfter(res)
			c.pauseFor(wait)
			if attempt >= maxRetries {
				return fmt.Errorf("%w: rate limited after %d attempts", ErrUnreachable, attempt)
			}
			c.log.Warn("anilist rate limited", "wait", wait)
			continue

		case res.StatusCode == http.StatusForbidden || res.StatusCode >= 500:
			if (repeatable || res.StatusCode == http.StatusForbidden) && again(attempt) {
				pause(attempt)
				continue
			}
		}

		if remaining(res) == 0 {
			c.log.Debug("anilist quota exhausted, pausing subsequent requests")
			c.pauseFor(c.untilReset(res))
		}

		var parsed response
		if err := json.Unmarshal(raw, &parsed); err != nil {
			return fmt.Errorf("%w: decode response (HTTP %d): %w", ErrUnreachable, res.StatusCode, err)
		}

		if len(parsed.Errors) > 0 {
			return parsed.Errors
		}
		if out == nil {
			return nil
		}
		return json.Unmarshal(parsed.Data, out)
	}
}

func (c *Client) post(ctx context.Context, body []byte) (*http.Response, []byte, error) {
	req, err := http.NewRequestWithContext(ctx, http.MethodPost, c.endpoint, bytes.NewReader(body))
	if err != nil {
		return nil, nil, err
	}
	req.Header.Set("Content-Type", "application/json")
	req.Header.Set("Accept", "application/json")

	req.Header.Set("Referer", Referer)
	if token := c.bearerFor(ctx); token != "" {
		req.Header.Set("Authorization", "Bearer "+token)
	}

	res, err := c.http.Do(req)
	if err != nil {
		return nil, nil, err
	}
	defer res.Body.Close()

	raw, err := io.ReadAll(io.LimitReader(res.Body, 32<<20))
	return res, raw, err
}

func (c *Client) sleep(ctx context.Context, d time.Duration) {
	select {
	case <-ctx.Done():
	case <-time.After(d):
	}
}

func (c *Client) pauseFor(d time.Duration) {
	until := time.Now().Add(d)
	c.mu.Lock()
	defer c.mu.Unlock()
	if until.After(c.pausedUntil) {
		c.pausedUntil = until
	}
}

func (c *Client) awaitPause(ctx context.Context) error {
	c.mu.Lock()
	wait := time.Until(c.pausedUntil)
	c.mu.Unlock()

	if wait <= 0 {
		return nil
	}
	select {
	case <-ctx.Done():
		return ctx.Err()
	case <-time.After(wait):
		return nil
	}
}

func retryAfter(res *http.Response) time.Duration {
	if v, err := strconv.Atoi(res.Header.Get("Retry-After")); err == nil && v > 0 {
		return time.Duration(v)*time.Second + 500*time.Millisecond
	}
	if v, err := strconv.ParseInt(res.Header.Get("X-RateLimit-Reset"), 10, 64); err == nil {
		if d := time.Until(time.Unix(v, 0)); d > 0 {
			return d + 500*time.Millisecond
		}
	}
	return time.Minute
}

func remaining(res *http.Response) int {
	v, err := strconv.Atoi(res.Header.Get("X-RateLimit-Remaining"))
	if err != nil {
		return -1
	}
	return v
}

func backoff(attempt int) time.Duration {
	return time.Duration(1<<attempt) * time.Second
}

func (e Errors) NotFound() bool {
	for _, err := range e {
		if err.Status == 404 {
			return true
		}
	}
	return false
}
