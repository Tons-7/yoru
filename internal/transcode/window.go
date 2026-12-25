package transcode

import (
	"cmp"
	"math"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"time"

	"yoru/internal/proc"
)

const (
	filmRoom     = 4 << 30
	keptBehind   = 5
	keptAhead    = 10
	behindWeight = 4
	askedLately  = time.Minute
	trimEvery    = time.Second

	heldName = "paused.pid"
)

func (m *Manager) endLeftBehind(dir string) {
	text, err := os.ReadFile(filepath.Join(dir, heldName))
	if err != nil {
		return
	}
	if pid, err := strconv.Atoi(strings.TrimSpace(string(text))); err == nil && pid > 1 && proc.EndPaused(pid, "ffmpeg") {
		m.log.Info("ended a conversion left behind by a crash", "pid", pid)
	}
}

func (s *Session) ask(n int) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.asked == nil {
		s.asked = map[int]time.Time{}
	}
	s.asked[n] = time.Now()
}

func (s *Session) viewersLocked() []int {
	var at []int
	for n, when := range s.asked {
		if next, ok := s.asked[n+1]; !ok || next.Before(when) {
			at = append(at, n)
		}
	}
	slices.SortFunc(at, func(a, b int) int { return cmp.Or(s.asked[b].Compare(s.asked[a]), b-a) })
	for i, n := range at {
		if i >= max(s.refs, 1) && time.Since(s.asked[n]) > askedLately {
			return at[:i]
		}
	}
	return at
}

func (s *Session) keepAround(r *run) {
	for {
		select {
		case <-r.exited:
			return
		case <-time.After(trimEvery):
			s.trim(r)
		}
	}
}

func (s *Session) trim(r *run) {
	s.advanceHead()
	sizes := s.pieceSizes()

	s.mu.Lock()
	defer s.mu.Unlock()
	if s.run != r {
		return
	}
	var total int64
	for _, size := range sizes {
		total += size
	}
	room := s.room
	if r.held {
		room -= room / 8
	}
	if total <= room {
		s.holdLocked(r, false)
		return
	}

	viewers := s.viewersLocked()
	if len(viewers) == 0 {
		viewers = []int{r.from}
	}
	near := -1
	for _, v := range viewers {
		if v <= s.headTo {
			near = max(near, v)
		}
	}
	if near < 0 {
		near = r.from - 1
	}
	lead := s.headTo - near
	if s.awaitedLocked() {
		lead = 0
	}

	type spare struct{ n, far int }
	var spares []spare
	for n := range sizes {
		if n > near && n >= r.from && n <= s.headTo+restartAfterSegments {
			continue
		}
		if far := farFrom(viewers, n); far > 0 {
			spares = append(spares, spare{n, far})
		}
	}
	slices.SortFunc(spares, func(a, b spare) int { return b.far - a.far })
	for _, p := range spares {
		if total <= room || lead > keptAhead && p.far <= lead {
			break
		}
		if s.forgetLocked(r, p.n) {
			total -= sizes[p.n]
		}
	}
	s.holdLocked(r, total > room && lead > keptAhead)
}

func (s *Session) awaitedLocked() bool {
	for n := range s.waiters {
		if n > s.headTo {
			return true
		}
	}
	return false
}

func farFrom(viewers []int, n int) int {
	nearest := math.MaxInt
	for _, v := range viewers {
		switch {
		case n >= v-keptBehind && n <= v+keptAhead:
			return 0
		case n < v:
			nearest = min(nearest, (v-n)*behindWeight)
		default:
			nearest = min(nearest, n-v)
		}
	}
	return nearest
}

func (s *Session) pieceSizes() map[int]int64 {
	sizes := map[int]int64{}
	if s.sliced() {
		s.mu.Lock()
		defer s.mu.Unlock()
		for n, seg := range s.segs {
			sizes[n] = seg.size
		}
		return sizes
	}
	entries, err := os.ReadDir(s.dir)
	if err != nil {
		return nil
	}
	for _, e := range entries {
		name, piece := strings.CutSuffix(e.Name(), ".mp4")
		n, err := strconv.Atoi(name)
		if !piece || err != nil {
			continue
		}
		if info, err := e.Info(); err == nil {
			sizes[n] = info.Size()
		}
	}
	return sizes
}

func (s *Session) forgetLocked(r *run, n int) bool {
	if s.sliced() {
		removeFiles(s.segs[n].parts)
		delete(s.segs, n)
	} else if err := os.Remove(s.SegmentPath(n)); err != nil {
		return false
	}
	if n >= r.from && n <= s.headTo {
		r.kept.Store(max(r.kept.Load(), int64(n+1)))
	}
	return true
}

func (s *Session) goneLocked(n int) bool {
	return s.run != nil && n >= s.run.from && n <= s.headTo && !s.madeByLocked(s.run, n)
}

func (s *Session) madeSomethingLocked(r *run) bool {
	return r.trimmed() || s.madeByLocked(r, r.from)
}

func (r *run) trimmed() bool { return r.kept.Load() > int64(r.from) }

func (s *Session) holdLocked(r *run, hold bool) {
	if hold == r.held {
		return
	}
	if hold {
		if closedChan(r.exited) || proc.Pause(r.cmd.Process) != nil {
			return
		}
		r.held, r.heldAt = true, time.Now()
		if err := os.WriteFile(filepath.Join(s.dir, heldName), []byte(strconv.Itoa(r.cmd.Process.Pid)), 0o644); err != nil {
			s.log.Debug("note the paused conversion", "err", err)
		}
		return
	}
	os.Remove(filepath.Join(s.dir, heldName))
	if err := proc.Resume(r.cmd.Process); err != nil {
		r.cmd.Process.Kill()
	}
	r.held, r.rested = false, r.rested+time.Since(r.heldAt)
}

func (r *run) worked() time.Duration {
	worked := time.Since(r.began) - r.rested
	if r.held {
		worked -= time.Since(r.heldAt)
	}
	return worked
}
