package tunnel

import (
	"bufio"
	"context"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"yoru/internal/proc"
)

var (
	publicURL  = regexp.MustCompile(`https://[a-z0-9-]+\.trycloudflare\.com`)
	registered = regexp.MustCompile(`(?i)\bregistered tunnel connection`)
	cutOff     = regexp.MustCompile(`(?i)unregistered tunnel connection|connection terminated|serve tunnel error|lost connection with the edge`)
	quicFailed = regexp.MustCompile(`(?i)failed to dial a quic connection`)
	fellBack   = regexp.MustCompile(`(?i)switching to fallback protocol`)
	connIndex  = regexp.MustCompile(`\bconnIndex=(\d+)`)
	logPrefix  = regexp.MustCompile(`^\S+\s+[A-Z]{3}\s+`)
)

var (
	openWait = 45 * time.Second
	lostWait = 40 * time.Second
)

const saidLines = 6

var ErrStopping = errors.New("Yoru is stopping")

var errNoAnswer = errors.New("Cloudflare didn't answer in time. A VPN or firewall may be blocking it")

type Tunnel struct {
	bin func() string
	log *slog.Logger

	mu      sync.Mutex
	run     *run
	onDrop  func()
	stopped bool
	tcp     bool
}

type run struct {
	target string
	tcp    bool
	cmd    *exec.Cmd
	ready  chan struct{}
	exited chan struct{}
	quic   chan struct{}
	url    string
	err    error
	killed atomic.Bool
	lost   atomic.Bool
	drop   func()
	useTCP func()

	quicOnce sync.Once
	saidMu   sync.Mutex
	said     []string
}

func (t *Tunnel) OnDrop(f func()) {
	t.mu.Lock()
	t.onDrop = f
	t.mu.Unlock()
}

func New(bin func() string, log *slog.Logger) *Tunnel {
	return &Tunnel{bin: bin, log: log}
}

func (r *run) over() bool {
	select {
	case <-r.exited:
		return true
	default:
		return false
	}
}

func (t *Tunnel) Open(ctx context.Context, target string) (string, error) {
	t.mu.Lock()
	if t.stopped {
		t.mu.Unlock()
		return "", ErrStopping
	}
	r := t.run
	if r == nil || r.target != target || r.over() {
		if r != nil {
			r.kill()
		}
		var err error
		if r, err = t.start(target); err != nil {
			t.run = nil
			t.mu.Unlock()
			return "", err
		}
		t.run = r
	}
	t.mu.Unlock()

	wait := time.NewTimer(openWait)
	defer wait.Stop()
	quic := r.quic
	for {
		select {
		case <-r.ready:
			return r.url, nil
		case <-r.exited:
			if next := t.replaced(r); next != nil {
				r, quic = next, next.quic
				wait.Reset(openWait)
				continue
			}
			return "", r.err
		case <-ctx.Done():
			return "", ctx.Err()
		case <-quic:
			next, err := t.overTCP(r)
			if err != nil {
				return "", err
			}
			if next == r {
				quic = nil
				continue
			}
			r, quic = next, next.quic
			wait.Reset(openWait)
		case <-wait.C:
			t.mu.Lock()
			if t.run == r {
				t.run = nil
			}
			t.mu.Unlock()
			r.kill()
			t.log.Warn("watch together tunnel didn't open", "tcp", r.tcp, "cloudflared", r.lastSaid())
			return "", errNoAnswer
		}
	}
}

func (t *Tunnel) overTCP(r *run) (*run, error) {
	t.mu.Lock()
	defer t.mu.Unlock()
	t.tcp = true
	if t.run != r {
		if t.run != nil && t.run.target == r.target && !t.run.over() {
			return t.run, nil
		}
		return r, nil
	}
	if t.stopped {
		return r, nil
	}
	r.kill()
	next, err := t.start(r.target)
	if err != nil {
		t.run = nil
		return nil, err
	}
	t.run = next
	t.log.Info("watch together tunnel tries TCP; QUIC didn't get through", "cloudflared", r.lastSaid())
	return next, nil
}

func (t *Tunnel) replaced(r *run) *run {
	t.mu.Lock()
	defer t.mu.Unlock()
	if t.run != nil && t.run != r && t.run.target == r.target && !t.run.over() {
		return t.run
	}
	return nil
}

func (t *Tunnel) Close() {
	t.mu.Lock()
	r := t.run
	t.run = nil
	t.mu.Unlock()
	if r != nil {
		r.kill()
		t.log.Info("watch together tunnel closed")
	}
}

func (t *Tunnel) Stop() {
	t.mu.Lock()
	t.stopped = true
	t.mu.Unlock()
	t.Close()
}

func (t *Tunnel) learnTCP() {
	t.mu.Lock()
	t.tcp = true
	t.mu.Unlock()
}

func (t *Tunnel) start(target string) (*run, error) {
	args := []string{"tunnel", "--no-autoupdate"}
	if own := ownConfig(); own != "" {
		args = append(args, "--config", own)
	}
	if t.tcp {
		args = append(args, "--protocol", "http2")
	}
	cmd := proc.Hide(exec.Command(t.bin(), append(args, "--url", target)...))
	out, err := cmd.StderrPipe()
	if err != nil {
		return nil, err
	}
	cmd.Stdout = io.Discard
	if err := cmd.Start(); err != nil {
		return nil, fmt.Errorf("start cloudflared: %w", err)
	}
	r := &run{target: target, tcp: t.tcp, cmd: cmd, ready: make(chan struct{}), exited: make(chan struct{}),
		quic: make(chan struct{}), drop: t.onDrop, useTCP: t.learnTCP}
	go r.watch(out, t.log)
	return r, nil
}

func (r *run) note(line string) {
	r.saidMu.Lock()
	r.said = append(r.said, logPrefix.ReplaceAllString(line, ""))
	if len(r.said) > saidLines {
		r.said = r.said[len(r.said)-saidLines:]
	}
	r.saidMu.Unlock()
}

func (r *run) lastSaid() string {
	r.saidMu.Lock()
	defer r.saidMu.Unlock()
	return strings.Join(r.said, " | ")
}

func (r *run) watch(out io.Reader, log *slog.Logger) {
	lines := bufio.NewScanner(out)
	var url, last string
	opened := false
	live := map[string]bool{}
	var gone *time.Timer
	for lines.Scan() {
		line := strings.TrimSpace(lines.Text())
		if line == "" {
			continue
		}
		last = line
		r.note(line)
		if url == "" {
			url = publicURL.FindString(line)
		}
		if fellBack.MatchString(line) {
			r.useTCP()
		}
		if quicFailed.MatchString(line) {
			r.useTCP()
			if !r.tcp && !opened {
				r.quicOnce.Do(func() { close(r.quic) })
			}
		}
		index := ""
		if m := connIndex.FindStringSubmatch(line); m != nil {
			index = m[1]
		}
		switch {
		case registered.MatchString(line):
			live[index] = true
			if gone != nil {
				gone.Stop()
				gone = nil
				log.Info("watch together tunnel reached Cloudflare again")
			}
			if !opened && url != "" {
				opened = true
				r.url = url
				close(r.ready)
				log.Info("watch together tunnel open", "url", url, "tcp", r.tcp)
			}
		case opened && cutOff.MatchString(line):
			delete(live, index)
			if len(live) == 0 && gone == nil {
				gone = time.AfterFunc(lostWait, r.lose)
			}
		}
	}
	if gone != nil {
		gone.Stop()
	}
	if err := lines.Err(); err != nil && last == "" {
		last = err.Error()
	}
	io.Copy(io.Discard, out)
	err := r.cmd.Wait()
	why := logPrefix.ReplaceAllString(last, "")
	switch {
	case why != "":
		r.err = fmt.Errorf("cloudflared stopped: %s", why)
	case err != nil:
		r.err = fmt.Errorf("cloudflared stopped: %w", err)
	default:
		r.err = errors.New("cloudflared stopped")
	}
	close(r.exited)
	if !opened {
		return
	}
	switch {
	case r.killed.Load():
		log.Info("watch together tunnel closed")
		return
	case r.lost.Load():
		log.Warn("watch together tunnel lost Cloudflare; opening a new one", "cloudflared", r.lastSaid())
	default:
		log.Warn("watch together tunnel ended", "err", r.err)
	}
	if r.drop != nil {
		go r.drop()
	}
}

func (r *run) lose() {
	if r.killed.Load() {
		return
	}
	r.lost.Store(true)
	if r.cmd.Process != nil {
		r.cmd.Process.Kill()
	}
}

func (r *run) kill() {
	r.killed.Store(true)
	if r.cmd.Process != nil {
		r.cmd.Process.Kill()
	}
}

func ownConfig() string {
	path := filepath.Join(os.TempDir(), "yoru-cloudflared.yml")
	if err := os.WriteFile(path, []byte("{}\n"), 0o600); err != nil {
		return ""
	}
	return path
}
