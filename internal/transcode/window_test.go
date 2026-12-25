package transcode

import (
	"bytes"
	"context"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"slices"
	"testing"
	"time"
)

func largeFilm(t *testing.T) string {
	t.Helper()
	ffmpeg, _ := binaries(t)
	return makeClip(t, ffmpeg, "film.mkv", "-f", "lavfi", "-i", "testsrc2=size=160x90:rate=24:duration=600",
		"-f", "lavfi", "-i", "sine=sample_rate=48000:duration=600", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", "-g", "48", "-c:a", "aac")
}

func openLarge(t *testing.T, clip string, want Want) (*Session, context.Context) {
	t.Helper()
	s, ctx := openVideo(t, clip, want)
	s.room = 1
	return s, ctx
}

func (s *Session) heldAt() (from, to int, held bool) {
	s.advanceHead()
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.headFrom, s.headTo, s.run != nil && s.run.held
}

func waitHeld(t *testing.T, s *Session) (from, to int) {
	t.Helper()
	for end := time.Now().Add(30 * time.Second); time.Now().Before(end); time.Sleep(50 * time.Millisecond) {
		if from, to, held := s.heldAt(); held {
			return from, to
		}
	}
	t.Fatalf("the pass never paused (produced: %v)", s.produced())
	return 0, 0
}

func onDisk(s *Session) []int {
	var all []int
	for n := range s.pieceSizes() {
		all = append(all, n)
	}
	slices.Sort(all)
	return all
}

func watch(t *testing.T, s *Session, ctx context.Context, from, to int) {
	t.Helper()
	for n := from; n <= to; n++ {
		if err := s.WaitSegment(ctx, n, 30*time.Second); err != nil {
			t.Fatalf("segment %d: %v (on disk: %v)", n, err, onDisk(s))
		}
		if len(segmentBytes(t, s, n)) == 0 {
			t.Fatalf("segment %d is empty", n)
		}
	}
}

func TestALargeFilmKeepsOnlyThePartAroundYou(t *testing.T) {
	clip := largeFilm(t)
	for name, want := range map[string]Want{"copied": {}, "converted": {Height: 72, Rate: 200_000}} {
		t.Run(name, func(t *testing.T) {
			s, ctx := openLarge(t, clip, want)
			if s.sliced() != (name == "copied") {
				t.Fatalf("plan: %+v", s.Plan)
			}
			watch(t, s, ctx, 0, 0)
			_, ahead := waitHeld(t, s)
			if ahead < keptAhead || ahead > keptAhead+8 {
				t.Errorf("paused %d pieces ahead", ahead)
			}
			time.Sleep(2 * time.Second)
			if _, still, _ := s.heldAt(); still != ahead {
				t.Errorf("a paused pass went on from %d to %d", ahead, still)
			}

			watch(t, s, ctx, 1, 9)
			time.Sleep(2 * trimEvery)
			kept := onDisk(s)
			if kept[0] != 9-keptBehind || kept[len(kept)-1] > 9+keptAhead+8 {
				t.Errorf("at 9 it keeps %v", kept)
			}

			watch(t, s, ctx, 6, 7)
			if from, _, _ := s.heldAt(); from != 0 {
				t.Errorf("a short jump back started a pass at %d", from)
			}

			began := time.Now()
			watch(t, s, ctx, 1, 2)
			if took := time.Since(began); took > 10*time.Second {
				t.Errorf("a far jump back took %s", took.Round(10*time.Millisecond))
			}
			if from, _, _ := s.heldAt(); from != 1 {
				t.Errorf("the pass runs from %d, want 1", from)
			}

			last := s.Segments - 1
			watch(t, s, ctx, last-2, last)
			waitExit(s)
			watch(t, s, ctx, 5, 6)
		})
	}
}

func TestAPassWhoseStartIsGoneStillCounts(t *testing.T) {
	film := makeFakeFilm(t)
	s := &Session{dir: t.TempDir(), Source: film, Segments: 100, Info: &MediaInfo{Duration: 600}, log: slog.New(slog.DiscardHandler)}
	r := &run{from: 10, began: time.Now().Add(-time.Minute)}
	r.kept.Store(20)
	for n := 20; n < 24; n++ {
		os.WriteFile(s.SegmentPath(n), []byte("x"), 0o644)
	}
	s.noteEnd(r, "")
	if s.cutOff(10) || s.cutOff(50) {
		t.Error("the film was taken for one that is cut short")
	}
	s.dropTail(r)
	if got := onDisk(s); !slices.Equal(got, []int{20, 21, 22}) {
		t.Errorf("kept %v; the last piece may be half written", got)
	}
}

func makeFakeFilm(t *testing.T) string {
	t.Helper()
	path := filepath.Join(t.TempDir(), "film.mkv")
	if err := os.WriteFile(path, []byte("film"), 0o644); err != nil {
		t.Fatal(err)
	}
	return path
}

func TestAPausedPassMakesTheSamePieces(t *testing.T) {
	clip := largeFilm(t)
	whole, ctx := openVideo(t, clip, Want{})
	engine := httptest.NewServer(http.FileServer(http.Dir(filepath.Dir(clip))))
	t.Cleanup(engine.Close)
	small, _ := openLarge(t, engine.URL+"/film.mkv", Want{})
	watch(t, small, ctx, 0, 0)
	waitHeld(t, small)
	for n := range 18 {
		watch(t, whole, ctx, n, n)
		watch(t, small, ctx, n, n)
		if !bytes.Equal(segmentBytes(t, whole, n), segmentBytes(t, small, n)) {
			t.Errorf("segment %d differs after a pause", n)
		}
	}
}

func TestTwoPeopleKeepTheirPartsOfALargeFilm(t *testing.T) {
	clip := largeFilm(t)
	s, ctx := openLarge(t, clip, Want{})
	people := func(n int) {
		s.mu.Lock()
		s.refs = n
		s.mu.Unlock()
	}
	people(2)
	defer people(1)
	watch(t, s, ctx, 0, 1)
	waitHeld(t, s)
	watch(t, s, ctx, 60, 61)
	waitHeld(t, s)
	passes := map[int]bool{}
	for i := range 8 {
		watch(t, s, ctx, 2+i, 2+i)
		watch(t, s, ctx, 62+i, 62+i)
		from, _, _ := s.heldAt()
		passes[from] = true
	}
	if len(passes) > 1 {
		t.Errorf("8 pieces each took passes from %v", passes)
	}
	time.Sleep(2 * trimEvery)
	kept := onDisk(s)
	for _, n := range []int{9, 69} {
		for back := range keptBehind + 1 {
			if !slices.Contains(kept, n-back) {
				t.Errorf("%d behind the one at %d is gone: %v", back, n, kept)
			}
		}
	}
	if len(kept) > 2*(keptBehind+keptAhead+10) {
		t.Errorf("%d pieces are kept: %v", len(kept), kept)
	}
}

func TestWhichPiecesGoFirst(t *testing.T) {
	now := time.Now()
	s := &Session{refs: 1, asked: map[int]time.Time{
		3: now.Add(-time.Hour), 40: now.Add(-3 * time.Second), 41: now.Add(-2 * time.Second), 80: now.Add(-10 * time.Minute),
	}}
	if at := s.viewersLocked(); !slices.Equal(at, []int{41}) {
		t.Errorf("one person is at %v, want 41", at)
	}
	s.refs = 2
	if at := s.viewersLocked(); !slices.Equal(at, []int{41, 80}) {
		t.Errorf("two people are at %v, want 41 and 80", at)
	}
	for n, far := range map[int]int{41: 0, 36: 0, 35: 24, 51: 0, 52: 11, 75: 0, 74: 24, 90: 0, 100: 20} {
		if got := farFrom([]int{41, 80}, n); got != far {
			t.Errorf("piece %d is %d away, want %d", n, got, far)
		}
	}
}

func TestTheGraphicsCardIsTriedAgain(t *testing.T) {
	m := NewManager("ffmpeg", "ffprobe", t.TempDir(), "h264_nvenc", slog.New(slog.DiscardHandler))
	if m.rest != 10*time.Minute {
		t.Errorf("rests for %s", m.rest)
	}
	m.rest = 200 * time.Millisecond
	m.SetNewer(map[string]string{"av1": "av1_nvenc", "hevc": "hevc_nvenc"})
	m.abandon("av1_nvenc")
	m.abandon("h264_nvenc")
	if m.currentEncoder() != softwareEncoder || len(m.NewerFormats()) != 0 || !m.Resting() {
		t.Fatalf("still on %s right after it refused", m.currentEncoder())
	}
	time.Sleep(time.Second)
	if m.currentEncoder() != "h264_nvenc" || m.Resting() || !slices.Equal(m.NewerFormats(), []string{"av1", "hevc"}) {
		t.Errorf("after the rest: %s and %v", m.currentEncoder(), m.NewerFormats())
	}

	m.abandon("h264_nvenc")
	m.SetEncoder("h264_qsv")
	time.Sleep(time.Second)
	if m.currentEncoder() != "h264_qsv" {
		t.Errorf("a card that was replaced came back as %s", m.currentEncoder())
	}
}
