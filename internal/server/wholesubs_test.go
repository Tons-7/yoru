package server

import (
	"bytes"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"yoru/internal/transcode"
)

const (
	stallFrom = 14 << 20
	stallTo   = 20 << 20
)

type slowDisk struct {
	h        *harness
	file     string
	url      string
	stalled  atomic.Int32
	broken   atomic.Bool
	released chan struct{}
	release  func()
}

type slowFile struct {
	*os.File
	disk *slowDisk
	gone <-chan struct{}
	at   int64
}

func (f *slowFile) Seek(offset int64, whence int) (int64, error) {
	at, err := f.File.Seek(offset, whence)
	f.at = at
	return at, err
}

func (f *slowFile) Read(p []byte) (int, error) {
	if f.at >= stallFrom && f.at < stallTo {
		select {
		case <-f.disk.released:
		default:
			f.disk.stalled.Add(1)
			defer f.disk.stalled.Add(-1)
			select {
			case <-f.disk.released:
			case <-f.gone:
				return 0, io.ErrUnexpectedEOF
			}
		}
	}
	n, err := f.File.Read(p)
	f.at += int64(n)
	return n, err
}

func newSlowDisk(t *testing.T) *slowDisk {
	t.Helper()
	h, _ := streamHarness(t)
	ffmpeg, _ := ffmpegBinaries(t)
	dir := t.TempDir()

	ass := strings.Builder{}
	ass.WriteString("[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n[V4+ Styles]\n" +
		"Format: Name, Fontname, Fontsize, PrimaryColour, Bold\nStyle: Default,Arial,48,&H00FFFFFF,0\nStyle: Sign,Impact,60,&H00FFFFFF,0\n\n" +
		"[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n")
	for at := 0; at < 300; at += 4 {
		span := fmt.Sprintf("0:%02d:%02d.00,0:%02d:%02d.50", at/60, at%60, at/60, at%60+2)
		fmt.Fprintf(&ass, "Dialogue: 0,%s,Default,,0,0,0,,line %d.\n", span, at)
		fmt.Fprintf(&ass, "Dialogue: 1,%s,Sign,,0,0,0,,{\\pos(300,200)}sign %d.\n", span, at)
	}
	subs := filepath.Join(dir, "subs.ass")
	if err := os.WriteFile(subs, []byte(ass.String()), 0o644); err != nil {
		t.Fatal(err)
	}
	d := &slowDisk{h: h, file: filepath.Join(dir, "long.mkv"), released: make(chan struct{})}
	d.release = sync.OnceFunc(func() { close(d.released) })
	if out, err := exec.Command(ffmpeg, "-y", "-hide_banner", "-loglevel", "error",
		"-f", "lavfi", "-i", "testsrc2=size=320x240:rate=24:duration=300", "-i", subs, "-map", "0:v", "-map", "1:s",
		"-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", "-g", "48",
		"-x264-params", "nal-hrd=cbr:filler=1", "-b:v", "2M", "-minrate", "2M", "-maxrate", "2M", "-bufsize", "2M",
		"-c:s", "copy", d.file).CombinedOutput(); err != nil {
		t.Fatalf("make the episode: %v\n%s", err, out)
	}

	files := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if d.broken.Load() {
			http.NotFound(w, r)
			return
		}
		f, err := os.Open(d.file)
		if err != nil {
			http.NotFound(w, r)
			return
		}
		defer f.Close()
		http.ServeContent(w, r, "long.mkv", time.Time{}, &slowFile{File: f, disk: d, gone: r.Context().Done()})
	}))
	t.Cleanup(files.Close)
	t.Cleanup(d.release)
	d.url = files.URL + "/long.mkv"

	wait := wholeReadWait
	wholeReadWait = 300 * time.Millisecond
	t.Cleanup(func() { wholeReadWait = wait })
	return d
}

func (d *slowDisk) open(t *testing.T, want transcode.Want) *transcode.Session {
	t.Helper()
	session, err := d.h.server.streams.OpenFor(t.Context(), sessionID(1, 1), d.url, d.url, nil, want)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { d.h.server.streams.Close(session.ID) })
	return session
}

func (d *slowDisk) reads() int {
	d.h.server.wholeMu.Lock()
	defer d.h.server.wholeMu.Unlock()
	return len(d.h.server.wholeReads)
}

func soonTrue(t *testing.T, what string, is func() bool) {
	t.Helper()
	for limit := time.Now().Add(20 * time.Second); !is(); time.Sleep(20 * time.Millisecond) {
		if time.Now().After(limit) {
			t.Fatal(what)
		}
	}
}

func subtitleLines(track []byte) []string {
	var out []string
	for line := range strings.Lines(string(track)) {
		if strings.HasPrefix(line, "Dialogue:") {
			out = append(out, strings.TrimSpace(line))
		}
	}
	return out
}

func TestALargeEpisodeShowsTheLinesAtTheResumePointFirst(t *testing.T) {
	d := newSlowDisk(t)
	if code, _ := d.h.call(t, "POST", "/api/progress", `{"animeId":1,"episode":1,"position":200,"duration":300,"played":100}`); code != http.StatusOK {
		t.Fatal(code)
	}
	session := d.open(t, transcode.Want{})
	track := "/api/stream/" + session.ID + "/subtitle/1"

	var both sync.WaitGroup
	for range 2 {
		both.Go(func() {
			code, header, body := d.h.fetch(t, "GET", track)
			if code != http.StatusOK || header.Get("X-Yoru-Complete") != "false" {
				t.Errorf("answered %d, complete %q", code, header.Get("X-Yoru-Complete"))
			}
			for _, want := range []string{"Style: Sign,Impact,60", ",line 200.", `{\pos(300,200)}sign 200.`, ",line 280."} {
				if !bytes.Contains(body, []byte(want)) {
					t.Errorf("the first answer lacks %q", want)
				}
			}
			if bytes.Contains(body, []byte(",line 0.")) {
				t.Error("the first answer has the start of the episode, which was not read yet")
			}
		})
	}
	both.Wait()
	soonTrue(t, "the whole track is not being read behind", func() bool { return d.stalled.Load() > 0 })
	if n := d.stalled.Load(); n != 1 || d.reads() != 1 {
		t.Fatalf("%d readers of the whole file and %d jobs, want 1 of each", n, d.reads())
	}
	if _, header, body := d.h.fetch(t, "GET", track+"?fill=0&at=215"); header.Get("X-Yoru-Complete") != "false" || !bytes.Contains(body, []byte(",line 200.")) {
		t.Fatalf("asking again during the read: complete %q", header.Get("X-Yoru-Complete"))
	}
	if n := d.stalled.Load(); n != 1 {
		t.Fatalf("asking again made it %d readers of the whole file", n)
	}

	d.release()
	var last []byte
	soonTrue(t, "the track never became complete", func() bool {
		_, header, body := d.h.fetch(t, "GET", track+"?fill=1&at=215")
		last = body
		return header.Get("X-Yoru-Complete") == "true"
	})
	plain, err := d.h.server.subtitles.Extract(t.Context(), d.file, t.TempDir(), 1, "ass", true)
	if err != nil {
		t.Fatal(err)
	}
	want, _ := os.ReadFile(plain)
	if !bytes.Equal(last, want) {
		t.Fatalf("the finished track is not the file's own: %d lines, want %d", len(subtitleLines(last)), len(subtitleLines(want)))
	}
	if len(subtitleLines(want)) != 150 {
		t.Fatalf("%d lines in the file, want 150", len(subtitleLines(want)))
	}
}

func TestCastsAndSavedEpisodesGetTheWholeTrack(t *testing.T) {
	d := newSlowDisk(t)
	saved := d.open(t, transcode.Want{Keep: true})
	shown := d.open(t, transcode.Want{})
	if !saved.Kept() || shown.Kept() || saved.ID == shown.ID {
		t.Fatalf("sessions %s and %s", saved.ID, shown.ID)
	}
	d.h.fetch(t, "GET", "/api/stream/"+shown.ID+"/subtitle/1?at=200")

	answers := make(chan string, 2)
	go func() {
		_, header, body := d.h.fetch(t, "GET", "/api/stream/"+saved.ID+"/subtitle/1")
		answers <- fmt.Sprintf("saved %s %d", header.Get("X-Yoru-Complete"), len(subtitleLines(body)))
	}()
	go func() {
		req := httptest.NewRequest("GET", "/", nil)
		req.SetPathValue("id", shown.ID)
		req.SetPathValue("track", "1")
		rec := httptest.NewRecorder()
		d.h.server.castSubtitle(rec, req, -1)
		answers <- fmt.Sprintf("cast %d", bytes.Count(rec.Body.Bytes(), []byte("-->")))
	}()
	select {
	case early := <-answers:
		t.Fatalf("answered before the file was read: %s", early)
	case <-time.After(time.Second):
	}
	d.release()
	got := []string{<-answers, <-answers}
	slices.Sort(got)
	if got[0] != "cast 75" || got[1] != "saved true 150" {
		t.Fatalf("got %q, want the whole track in both", got)
	}
}

func TestClosingTheEpisodeStopsTheSubtitleRead(t *testing.T) {
	d := newSlowDisk(t)
	session := d.open(t, transcode.Want{})
	if code, _, _ := d.h.fetch(t, "GET", "/api/stream/"+session.ID+"/subtitle/1?at=200"); code != http.StatusOK {
		t.Fatal(code)
	}
	soonTrue(t, "the whole track is not being read behind", func() bool { return d.stalled.Load() == 1 })
	if !d.h.server.streams.Close(session.ID) {
		t.Fatal("not closed")
	}
	if _, err := os.Stat(session.Dir()); err == nil {
		t.Error("the closed episode left its folder behind")
	}
	soonTrue(t, "the read goes on after the episode was closed", func() bool { return d.stalled.Load() == 0 && d.reads() == 0 })
	if _, err := os.Stat(session.Dir()); err == nil {
		t.Error("the stopped read made the folder again")
	}
}

func TestAFailedSubtitleReadRunsAgain(t *testing.T) {
	d := newSlowDisk(t)
	d.release()
	session := d.open(t, transcode.Want{})
	track := "/api/stream/" + session.ID + "/subtitle/1"

	d.broken.Store(true)
	if code, _, _ := d.h.fetch(t, "GET", track); code == http.StatusOK {
		t.Fatal("a file that can't be read answered with subtitles")
	}
	d.broken.Store(false)
	soonTrue(t, "the track never became complete", func() bool {
		code, header, body := d.h.fetch(t, "GET", track)
		return code == http.StatusOK && header.Get("X-Yoru-Complete") == "true" && len(subtitleLines(body)) == 150
	})
}
