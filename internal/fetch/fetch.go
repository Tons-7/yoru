package fetch

import (
	"context"
	"errors"
	"fmt"
	"io"
	"net/http"
	"strings"
	"time"
)

var ErrStalled = errors.New("the download stopped: no data for a minute")

type Status struct{ Code int }

func (s Status) Error() string { return fmt.Sprintf("HTTP %d", s.Code) }

const resumeTries = 4

var resumeWait = time.Second

type Body struct {
	Total int64

	ctx       context.Context
	client    http.Client
	url       string
	agent     string
	stall     time.Duration
	validator string

	body   io.ReadCloser
	quiet  *time.Timer
	cause  func() error
	cancel context.CancelCauseFunc
	done   int64
	tries  int
}

func Open(ctx context.Context, client *http.Client, url, agent string, stall time.Duration) (*Body, error) {
	b := &Body{ctx: ctx, client: *client, url: url, agent: agent, stall: stall}
	b.client.Timeout = 0
	res, err := b.ask()
	if err != nil {
		return nil, err
	}
	if res.StatusCode != http.StatusOK {
		b.Close()
		return nil, Status{res.StatusCode}
	}
	b.Total = res.ContentLength
	switch tag := res.Header.Get("ETag"); {
	case res.Uncompressed || strings.HasPrefix(tag, "W/"):
	case tag != "":
		b.validator = tag
	default:
		b.validator = res.Header.Get("Last-Modified")
	}
	return b, nil
}

func (b *Body) ask() (*http.Response, error) {
	ctx, cancel := context.WithCancelCause(b.ctx)
	quiet := time.AfterFunc(b.stall, func() { cancel(ErrStalled) })
	b.cancel, b.quiet = cancel, quiet
	b.cause = func() error { return context.Cause(ctx) }
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, b.url, nil)
	if err != nil {
		b.Close()
		return nil, err
	}
	req.Header.Set("User-Agent", b.agent)
	if b.done > 0 {
		req.Header.Set("Range", fmt.Sprintf("bytes=%d-", b.done))
		req.Header.Set("If-Range", b.validator)
	}
	res, err := b.client.Do(req)
	if err != nil {
		err = b.stalledOr(err)
		b.Close()
		return nil, err
	}
	b.body = res.Body
	return res, nil
}

func (b *Body) stalledOr(err error) error {
	if errors.Is(b.cause(), ErrStalled) {
		return ErrStalled
	}
	return err
}

func (b *Body) Read(p []byte) (int, error) {
	for {
		n, err := b.body.Read(p)
		if n > 0 {
			b.quiet.Reset(b.stall)
			b.done += int64(n)
			b.tries = 0
			return n, nil
		}
		switch {
		case err == nil:
			return 0, nil
		case err == io.EOF && (b.Total < 0 || b.done >= b.Total):
			return 0, io.EOF
		case err == io.EOF:
			err = io.ErrUnexpectedEOF
		}
		err = b.stalledOr(err)
		if !b.resume() {
			return 0, err
		}
	}
}

func (b *Body) resume() bool {
	if b.validator == "" || b.done == 0 {
		return false
	}
	for b.tries < resumeTries {
		b.tries++
		b.Close()
		select {
		case <-b.ctx.Done():
			return false
		case <-time.After(time.Duration(b.tries) * resumeWait):
		}
		res, err := b.ask()
		if err != nil {
			continue
		}
		if res.StatusCode >= 500 {
			continue
		}
		return res.StatusCode == http.StatusPartialContent &&
			strings.HasPrefix(res.Header.Get("Content-Range"), fmt.Sprintf("bytes %d-", b.done))
	}
	return false
}

func (b *Body) Close() error {
	b.quiet.Stop()
	b.cancel(nil)
	if b.body != nil {
		b.body.Close()
	}
	return nil
}
