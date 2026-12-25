package anilist

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"sync"
	"time"
)

type Archive interface {
	LoadAnswer(ctx context.Context, key string) (body []byte, at time.Time, ok bool)
	SaveAnswer(ctx context.Context, key string, body []byte) error
}

func (c *Client) SetArchive(a Archive) {
	c.mu.Lock()
	c.archive = a
	c.mu.Unlock()
}

func (c *Client) archiver() Archive {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.archive
}

const (
	downFor   = 30 * time.Second
	pageTry   = 8 * time.Second
	pageLimit = 15 * time.Second
)

func (c *Client) markDown() {
	c.mu.Lock()
	c.downUntil, c.unanswered = time.Now().Add(downFor), true
	c.mu.Unlock()
}

func (c *Client) markUp() {
	c.mu.Lock()
	c.downUntil, c.unanswered = time.Time{}, false
	c.mu.Unlock()
}

func (c *Client) noteKept(ctx context.Context) {
	c.mu.Lock()
	unanswered := c.unanswered
	c.mu.Unlock()
	if !unanswered {
		servedFrom(ctx).noteLive()
	}
}

var ErrDown = errors.New("AniList isn't answering right now")

type pageKey struct{}

func forPage(ctx context.Context) context.Context {
	if servedFrom(ctx) == nil || ctx.Value(backgroundKey{}) != nil {
		return ctx
	}
	return context.WithValue(ctx, pageKey{}, true)
}

func (c *Client) Down() bool { return c.isDown() }

func (c *Client) isDown() bool {
	c.mu.Lock()
	defer c.mu.Unlock()
	return time.Now().Before(c.downUntil)
}

func archiveKey(body []byte, account string) string {
	sum := sha256.New()
	sum.Write(body)
	if account != "" {
		sum.Write([]byte{1})
		sum.Write([]byte(account))
	}
	return hex.EncodeToString(sum.Sum(nil))
}

func Unreachable(ctx context.Context, err error) bool { return unreachable(ctx, err) }

func unreachable(ctx context.Context, err error) bool {
	if err == nil || ctx.Err() != nil || errors.Is(err, ErrBusy) {
		return false
	}
	if gql, ok := errors.AsType[Errors](err); ok {
		for _, e := range gql {
			if e.Status >= 500 || e.Status == 403 || e.Status == 429 {
				return true
			}
		}
		return false
	}
	return true
}

type servedKey struct{}

type Served struct {
	mu         sync.Mutex
	live       bool
	saved      time.Time
	refreshing bool
}

func WithServed(ctx context.Context) (context.Context, *Served) {
	s := &Served{}
	return context.WithValue(ctx, servedKey{}, s), s
}

func servedFrom(ctx context.Context) *Served {
	s, _ := ctx.Value(servedKey{}).(*Served)
	return s
}

func UsedSaved(ctx context.Context) bool {
	s := servedFrom(ctx)
	if s == nil {
		return false
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	return !s.saved.IsZero() || s.refreshing
}

func NoteRefreshing(ctx context.Context) {
	servedFrom(ctx).noteRefreshing()
}

func (s *Served) Refreshing() bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.refreshing
}

func (s *Served) noteRefreshing() {
	if s == nil {
		return
	}
	s.mu.Lock()
	s.refreshing = true
	s.mu.Unlock()
}

func NoteSaved(ctx context.Context, at time.Time) {
	servedFrom(ctx).noteSaved(at)
}

func (s *Served) Result() (live bool, saved time.Time) {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.live, s.saved
}

func (s *Served) noteLive() {
	if s == nil {
		return
	}
	s.mu.Lock()
	s.live = true
	s.mu.Unlock()
}

func (s *Served) noteSaved(at time.Time) {
	if s == nil {
		return
	}
	s.mu.Lock()
	if s.saved.IsZero() || at.Before(s.saved) {
		s.saved = at
	}
	s.mu.Unlock()
}

type ownKey struct{}

func ownAnswer(ctx context.Context) context.Context { return context.WithValue(ctx, ownKey{}, true) }

func keepsAnswers(ctx context.Context) bool { return ctx.Value(ownKey{}) == nil }

func (c *Client) fromArchive(ctx context.Context, key string, out any) bool {
	served, archive := servedFrom(ctx), c.archiver()
	if served == nil || archive == nil || !keepsAnswers(ctx) {
		return false
	}
	body, at, ok := archive.LoadAnswer(ctx, key)
	if !ok || decodeInto(body, out) != nil {
		return false
	}
	served.noteSaved(at)
	return true
}

var recheckWait = 10 * time.Second

const recheckQuery = `query Recheck { Page(perPage: 1) { pageInfo { total } } }`

func (c *Client) Recheck(ctx context.Context) error {
	c.mu.Lock()
	was := c.downUntil
	c.downUntil = time.Time{}
	c.mu.Unlock()
	var out struct{}
	ctx, cancel := context.WithTimeout(ctx, recheckWait)
	defer cancel()
	err := c.QueryFresh(context.WithValue(ctx, anonymousKey{}, true), recheckQuery, nil, &out)
	c.mu.Lock()
	defer c.mu.Unlock()
	if err == nil {
		c.unanswered = false
	} else if c.downUntil.Before(was) {
		c.downUntil = was
	}
	return err
}
