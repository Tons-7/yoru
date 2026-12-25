package transcode

import (
	"bytes"
	"context"
	"encoding/binary"
	"errors"
	"io"
	"log/slog"
	"math"
	"os"
	"path/filepath"
	"slices"
	"testing"
	"time"
)

func quietManager(t *testing.T) *Manager {
	t.Helper()
	return NewManager("ffmpeg", "ffprobe", t.TempDir(), "libx264", slog.New(slog.NewTextHandler(io.Discard, nil)))
}

func seatedSession(t *testing.T, m *Manager, id, source string) *Session {
	t.Helper()
	dir := filepath.Join(m.root, "hls", id+"-1")
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	s := &Session{ID: id, Source: source, Info: &MediaInfo{}, dir: dir, refs: 1, touched: time.Now(), log: m.log}
	m.mu.Lock()
	m.sessions[id] = s
	m.mu.Unlock()
	return s
}

func TestWhichFoldersBelongToASession(t *testing.T) {
	m := quietManager(t)
	in := func(parts ...string) string { return filepath.Join(append([]string{m.root, "hls"}, parts...)...) }
	for path, want := range map[string]bool{
		in("1-2-7"):                    true,
		in("1-2-7", "0.mp4"):           true,
		in("1-2-"):                     false,
		in("1-2"):                      false,
		in("1-20-7"):                   false,
		in("1-2-dev5-7"):               false,
		in("1-2-7x"):                   false,
		in("11-2-7"):                   false,
		filepath.Join(m.root, "1-2-7"): false,
	} {
		if got := m.Owns("1-2", path); got != want {
			t.Errorf("%s: %v, want %v", path, got, want)
		}
	}
	if !m.Owns("1-2-dev5", in("1-2-dev5-9", "0.mp4")) {
		t.Error("a device's own folder is not its session's")
	}
}

func TestStaleOutputIsClearedAtTheStart(t *testing.T) {
	m := quietManager(t)
	if n, err := m.Purge(); n != 0 || err != nil {
		t.Fatalf("with no folder yet: %d, %v", n, err)
	}
	for _, p := range []string{"hls/1-1-1/0.mp4", "hls/2-1-4/init.mp4", "thumbs/1/sheet.jpg", "keep.txt"} {
		path := filepath.Join(m.root, filepath.FromSlash(p))
		os.MkdirAll(filepath.Dir(path), 0o755)
		os.WriteFile(path, []byte("x"), 0o644)
	}
	if n, err := m.Purge(); n != 2 || err != nil {
		t.Fatalf("cleared %d, %v", n, err)
	}
	for p, want := range map[string]bool{"hls": true, "hls/1-1-1": false, "hls/2-1-4": false, "thumbs/1/sheet.jpg": true, "keep.txt": true} {
		_, err := os.Stat(filepath.Join(m.root, filepath.FromSlash(p)))
		if (err == nil) != want {
			t.Errorf("%s left: %v, want %v", p, err == nil, want)
		}
	}
	if n, err := m.Purge(); n != 0 || err != nil {
		t.Fatalf("again: %d, %v", n, err)
	}
}

func TestIdleSessionsExpireAndTheRestCloseAtExit(t *testing.T) {
	was := reapEvery
	reapEvery = 10 * time.Millisecond
	t.Cleanup(func() { reapEvery = was })
	m := quietManager(t)
	idle := make(chan string, 4)
	m.OnIdle(func(id string) { idle <- id })
	old, busy := seatedSession(t, m, "1-1", "a.mkv"), seatedSession(t, m, "2-1", "b.mkv")
	old.mu.Lock()
	old.touched = time.Now().Add(-sessionIdle - time.Second)
	old.mu.Unlock()

	ctx, cancel := context.WithCancel(t.Context())
	done := make(chan struct{})
	go func() { m.Reap(ctx); close(done) }()
	select {
	case id := <-idle:
		if id != "1-1" {
			t.Fatalf("%s was reported idle", id)
		}
	case <-time.After(5 * time.Second):
		t.Fatal("the idle session never expired")
	}
	time.Sleep(50 * time.Millisecond)
	if _, ok := m.Peek("1-1"); ok {
		t.Error("the expired session is still held")
	}
	if _, err := os.Stat(old.dir); err == nil {
		t.Error("the expired session's folder is still there")
	}
	if _, ok := m.Peek("2-1"); !ok {
		t.Fatal("a session in use expired")
	}
	cancel()
	<-done
	if _, err := os.Stat(busy.dir); err == nil || len(m.Sources()) != 0 {
		t.Error("a session outlived the exit")
	}
	if len(idle) != 0 {
		t.Error("the exit counted as idling")
	}
}

func TestFindingAnEpisodesSession(t *testing.T) {
	m := quietManager(t)
	if _, ok := m.Episode("1-2"); ok {
		t.Fatal("found an episode nobody opened")
	}
	other := seatedSession(t, m, "1-20", "x.mkv")
	if s, ok := m.Episode("1-2"); ok {
		t.Fatalf("episode 2 is taken for %s", s.ID)
	}
	device := seatedSession(t, m, "1-2-dev1", "b.mkv")
	if s, ok := m.Episode("1-2"); !ok || s != device {
		t.Fatalf("a device's own variant is not found for its episode: %v", ok)
	}
	plain := seatedSession(t, m, "1-2", "a.mkv")
	if s, ok := m.Episode("1-2"); !ok || s != plain {
		t.Fatal("the plain session should come first")
	}
	if s, ok := m.Episode("1-20"); !ok || s != other {
		t.Fatal("episode 20 is not found")
	}
}

func TestWhatCountsAsConverting(t *testing.T) {
	m := quietManager(t)
	s := seatedSession(t, m, "1-1", "a.mkv")
	for name, c := range map[string]struct {
		run     *run
		copies  bool
		encoder string
		want    bool
	}{
		"nothing running":       {nil, false, "libx264", false},
		"copied as it is":       {&run{}, true, "libx264", false},
		"on the graphics card":  {&run{}, false, "h264_nvenc", false},
		"on the processor":      {&run{}, false, "libx264", true},
		"software, not started": {nil, false, "libx264", false},
	} {
		s.mu.Lock()
		s.run, s.Plan.VideoCopy, s.encoder = c.run, c.copies, c.encoder
		s.mu.Unlock()
		if got := m.Converting(); got != c.want {
			t.Errorf("%s: %v", name, got)
		}
	}
}

func TestAChangedFileReplacesEveryVariantOfTheEpisode(t *testing.T) {
	m := quietManager(t)
	was, now := fileStamp{1, 1}, fileStamp{2, 2}
	for id, source := range map[string]string{"1-2": "own.mkv", "1-2-keep": "own.mkv", "1-2-dev1": "own.mkv", "1-20": "own.mkv", "1-2-src1": "other.mkv"} {
		seatedSession(t, m, id, source).stamp = was
	}
	seatedSession(t, m, "1-2-fs", "own.mkv").stamp = now
	m.mu.Lock()
	got := m.changedFiles("1-2", "own.mkv", now)
	m.mu.Unlock()
	slices.Sort(got)
	if !slices.Equal(got, []string{"1-2", "1-2-dev1", "1-2-keep"}) {
		t.Errorf("replaced %v, want every variant of the file as it was, and no other release", got)
	}
}

func TestEachReleaseOfAnEpisodeHasItsOwnName(t *testing.T) {
	m := quietManager(t)
	name := func(source string) string {
		m.mu.Lock()
		defer m.mu.Unlock()
		id, _ := m.nameFor("1-2", source, fileStamp{})
		return id
	}
	if got := name("b.mkv"); got != "1-2" {
		t.Fatalf("the first release is named %s", got)
	}
	first := seatedSession(t, m, "1-2", "a.mkv")
	if m.OtherSource("1-2", "a.mkv") || !m.OtherSource("1-2", "b.mkv") {
		t.Error("whether another release is open is told wrong")
	}
	apart := name("b.mkv")
	if apart == "1-2" || BaseID(apart) != "1-2" || !sessionFolder.MatchString(apart+"-7") || name("c.mkv") == apart {
		t.Fatalf("the second release is named %s", apart)
	}
	second := seatedSession(t, m, apart, "b.mkv")
	if !m.OtherSource("1-2", "a.mkv") {
		t.Error("the second release is not seen beside the first")
	}
	m.mu.Lock()
	delete(m.sessions, "1-2")
	id, s := m.nameFor("1-2", "b.mkv", fileStamp{})
	m.mu.Unlock()
	if id != apart || s != second || s == first {
		t.Errorf("with the first gone, its release is looked for as %s", id)
	}
}

func TestAStreamOnATVWaitsAnHour(t *testing.T) {
	m := quietManager(t)
	s := seatedSession(t, m, "1-1", "a.mkv")
	paused := func(d time.Duration) bool {
		s.mu.Lock()
		s.touched = time.Now().Add(-d)
		s.mu.Unlock()
		return m.expire("1-1", s)
	}
	s.WaitLonger(true)
	if paused(55 * time.Minute) {
		t.Fatal("a TV paused for 55 minutes lost its stream")
	}
	if !paused(61 * time.Minute) {
		t.Fatal("a TV's stream stays after an hour")
	}
	s = seatedSession(t, m, "1-1", "a.mkv")
	s.WaitLonger(true)
	s.WaitLonger(false)
	if !paused(11 * time.Minute) {
		t.Error("a TV that has the whole episode still holds its stream for an hour")
	}
}

func TestClosingWhileAPassStartsLeavesNoEncoder(t *testing.T) {
	m := quietManager(t)
	s := seatedSession(t, m, "1-1", "a.mkv")
	s.closed = true
	if err := s.start(0); !errors.Is(err, errSessionClosed) {
		t.Fatalf("a closed session started: %v", err)
	}

	exe, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	t.Setenv("YORU_FAKE_HANG", "1")
	s = seatedSession(t, m, "2-1", "a.mkv")
	s.ffmpeg, s.Segments, s.Info = exe, 10, &MediaInfo{Duration: 60}
	r, err := s.launch(0)
	if err != nil {
		t.Fatal(err)
	}
	s.mu.Lock()
	s.run = r
	s.mu.Unlock()
	go s.await(r)
	m.discardSession(s)
	select {
	case <-r.exited:
	case <-time.After(5 * time.Second):
		t.Fatal("the encoder outlived its session")
	}
	if _, err := os.Stat(s.dir); err == nil {
		t.Error("the session's folder is still there")
	}
	if err := s.start(0); !errors.Is(err, errSessionClosed) {
		t.Errorf("started again after closing: %v", err)
	}
}

func TestKeyframesMustCoverTheEpisode(t *testing.T) {
	every := func(step, to float64) (out []float64) {
		for at := 0.0; at < to; at += step {
			out = append(out, at)
		}
		return out
	}
	for name, c := range map[string]struct {
		keys     []float64
		duration float64
		ok       bool
	}{
		"whole":                 {every(5, 1400), 1400, true},
		"nothing at the start":  {every(5, 1400)[10:], 1400, false},
		"a hole in the middle":  {slices.Concat(every(5, 600), every(5, 1400)[140:]), 1400, false},
		"ends too early":        {every(5, 1300), 1400, false},
		"ends just close by":    {every(5, 1375), 1400, true},
		"thirty seconds apart":  {every(30, 1400), 1400, true},
		"no length known":       {every(5, 1400), 0, true},
		"nothing at all":        {nil, 1400, false},
		"a very short episode":  {nil, 20, true},
		"later than its length": {every(5, 1500), 1400, true},
	} {
		if err := coversEpisode(c.keys, c.duration); (err == nil) != c.ok {
			t.Errorf("%s: %v", name, err)
		}
	}
}

func mp4Box(typ string, body ...[]byte) []byte {
	out := binary.BigEndian.AppendUint32(nil, 0)
	out = append(out, typ...)
	for _, b := range body {
		out = append(out, b...)
	}
	binary.BigEndian.PutUint32(out, uint32(len(out)))
	return out
}

func TestAPartStartIsFoundInAnOversizedHeader(t *testing.T) {
	tracks := map[uint32]fmp4Track{1: {timescale: 1000, video: true}}
	tfhd := mp4Box("tfhd", make([]byte, 4), binary.BigEndian.AppendUint32(nil, 1))
	tfdt := mp4Box("tfdt", make([]byte, 4), binary.BigEndian.AppendUint32(nil, 12500))
	trun := mp4Box("trun", make([]byte, 4), binary.BigEndian.AppendUint32(nil, 1), make([]byte, 64))
	for name, padding := range map[string]int{"small": 100, "larger than one read": 300 << 10} {
		moof := mp4Box("moof", mp4Box("free", make([]byte, padding)), mp4Box("traf", tfhd, tfdt, trun))
		path := filepath.Join(t.TempDir(), "p.mp4")
		if err := os.WriteFile(path, append(mp4Box("styp", []byte("msdh")), append(moof, mp4Box("mdat", make([]byte, 1000))...)...), 0o644); err != nil {
			t.Fatal(err)
		}
		at, ok, err := partStart(tracks, path)
		if err != nil || !ok || math.Abs(at-12.5) > 0.001 {
			t.Errorf("%s: %v %v %v, want 12.5", name, at, ok, err)
		}
	}
	if _, _, err := partStart(tracks, filepath.Join(t.TempDir(), "none.mp4")); !errors.Is(err, os.ErrNotExist) {
		t.Errorf("a missing part: %v", err)
	}
}

func TestASegmentReplacedWhileItOpensIsOpenedAgain(t *testing.T) {
	dir := t.TempDir()
	s := &Session{dir: dir, starts: []float64{0, 6}, Segments: 2, Info: &MediaInfo{Duration: 12}, log: slog.New(slog.DiscardHandler)}
	gone := filepath.Join(dir, "gone.mp4")
	s.segs = map[int]sliceSegment{0: {parts: []string{gone}}}
	if _, err := s.OpenSegment(0); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("missing parts: %v", err)
	}
	if _, err := s.OpenSegment(1); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("no such segment: %v", err)
	}
	os.WriteFile(gone, []byte("now here"), 0o644)
	r, err := s.OpenSegment(0)
	if err != nil || r.Size() != 8 {
		t.Fatalf("%v", err)
	}
	r.Close()
}

func TestACutPassesTrailerIsNotServedBeforeItIsJudged(t *testing.T) {
	dir := t.TempDir()
	r := &run{from: 0, exited: make(chan struct{}), began: time.Now().Add(-time.Minute)}
	s := &Session{dir: dir, Segments: 10, Info: &MediaInfo{Duration: 60}, log: slog.New(slog.DiscardHandler), run: r, headTo: 1}
	for n := range 2 {
		if err := os.WriteFile(s.SegmentPath(n), append(mp4Box("moof", make([]byte, 16)), mp4Box("mdat", make([]byte, 64))...), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	if s.unsettled(0) || s.unsettled(1) {
		t.Fatal("a running pass counts as unsettled")
	}
	close(r.exited)
	if s.unsettled(0) || !s.unsettled(1) {
		t.Fatalf("first %v, last %v; want only the last segment held back", s.unsettled(0), s.unsettled(1))
	}
	ctx, cancel := context.WithTimeout(t.Context(), 400*time.Millisecond)
	defer cancel()
	if err := s.WaitSegment(ctx, 1, time.Second); !errors.Is(err, context.DeadlineExceeded) {
		t.Fatalf("the trailer: %v, want it waited on", err)
	}
	if err := s.WaitSegment(t.Context(), 0, time.Second); err != nil {
		t.Fatalf("the whole segment before it: %v", err)
	}
}

func TestFontsWithoutAnExtensionAreNamed(t *testing.T) {
	dir := t.TempDir()
	for name, head := range map[string]string{
		"Plain": "\x00\x01\x00\x00rest", "Open.bin": "OTTOrest", "Packed": "wOF2rest", "Named.ttf": "\x00\x01\x00\x00rest",
		"notes.txt": "hello there", "tiny": "x",
	} {
		os.WriteFile(filepath.Join(dir, name), []byte(head), 0o644)
	}
	nameFonts(dir)
	var got []string
	for _, f := range listFonts(dir) {
		got = append(got, f.Name)
	}
	slices.Sort(got)
	if want := []string{"Named.ttf", "Open.bin.otf", "Packed.woff2", "Plain.ttf"}; !slices.Equal(got, want) {
		t.Errorf("fonts %v, want %v", got, want)
	}
}

func TestAHungDiskDoesNotHoldTheIndex(t *testing.T) {
	was, disk := openReaderAt, hungDisk{asked: make(chan struct{}, 1), answers: make(chan struct{})}
	t.Cleanup(func() { close(disk.answers); openReaderAt = was })
	openReaderAt = func(context.Context, string) (io.ReaderAt, int64, func(), error) {
		return disk, 1 << 20, func() {}, nil
	}
	ctx, cancel := context.WithCancel(t.Context())
	defer cancel()
	go func() {
		<-disk.asked
		cancel()
	}()
	gave := make(chan error, 1)
	go func() {
		_, err := keyframesOf(ctx, "hung.mkv")
		gave <- err
	}()
	select {
	case err := <-gave:
		if !errors.Is(err, context.Canceled) {
			t.Errorf("a hung read gave %v, want context.Canceled", err)
		}
	case <-time.After(5 * time.Second):
		t.Fatal("a hung read held the index")
	}
}

type hungDisk struct{ asked, answers chan struct{} }

func (d hungDisk) ReadAt([]byte, int64) (int, error) {
	select {
	case d.asked <- struct{}{}:
	default:
	}
	<-d.answers
	return 0, io.EOF
}

func FuzzMatroska(f *testing.F) {
	ebml := []byte{0x1A, 0x45, 0xDF, 0xA3, 0x84, 0x42, 0x86, 0x81, 0x01}
	segment := []byte{0x18, 0x53, 0x80, 0x67, 0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF}
	tracks := []byte{0x16, 0x54, 0xAE, 0x6B, 0x88, 0xAE, 0x86, 0xD7, 0x81, 0x01, 0x83, 0x81, 0x01}
	cues := []byte{0x1C, 0x53, 0xBB, 0x6B, 0x8B, 0xBB, 0x89, 0xB3, 0x81, 0x05, 0xB7, 0x84, 0xF7, 0x81, 0x01, 0xF1, 0x00}
	f.Add(slices.Concat(ebml, segment, tracks, cues))
	f.Add(slices.Concat(ebml, segment, []byte{0x11, 0x4D, 0x9B, 0x74, 0x90, 0x4D, 0xBB, 0x8E, 0x53, 0xAB, 0x84, 0x1C, 0x53, 0xBB, 0x6B, 0x53, 0xAC, 0x84, 0xFF, 0xFF, 0xFF, 0xFF}))
	f.Add([]byte{0x1A, 0x45, 0xDF, 0xA3, 0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x18, 0x53, 0x80, 0x67, 0xFF})
	f.Add(slices.Concat(mkvClusterID, []byte{0x01, 0, 0, 0, 0, 0, 0x10, 0, 0xBF, 0x84, 1, 2, 3, 4, 0xE7, 0x82, 0x03, 0xE8, 0xA3}))
	f.Fuzz(func(t *testing.T, data []byte) {
		r, size := bytes.NewReader(data), int64(len(data))
		matroskaKeyframes(r, size)
		clusterHead(r, size, []Span{{0, size}})
		scanClusters(context.Background(), r, Span{0, size}, 1_000_000)
		readCluster(data, 1_000_000)
		fields(data)
	})
}
