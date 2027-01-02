package server

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"image"
	"image/color"
	"image/jpeg"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"yoru/internal/config"
	"yoru/internal/store"
)

func (h *harness) raw(from, target string) *httptest.ResponseRecorder {
	req := httptest.NewRequest("GET", target, nil)
	req.RemoteAddr, req.Host = from, "127.0.0.1:4321"
	rec := httptest.NewRecorder()
	h.handler.ServeHTTP(rec, req)
	return rec
}

func pictureSite(t *testing.T, broken ...string) *atomic.Int32 {
	t.Helper()
	var asked atomic.Int32
	img := image.NewRGBA(image.Rect(0, 0, 1000, 500))
	for i := range img.Pix {
		img.Pix[i] = 200
	}
	var body bytes.Buffer
	if err := jpeg.Encode(&body, img, nil); err != nil {
		t.Fatal(err)
	}
	was := artClient.Transport
	artClient.Transport = answerer(func(r *http.Request) (*http.Response, error) {
		asked.Add(1)
		for _, host := range broken {
			if r.URL.Host == host {
				return nil, errors.New("down")
			}
		}
		return &http.Response{StatusCode: 200, Header: http.Header{}, Body: io.NopCloser(bytes.NewReader(body.Bytes())), Request: r}, nil
	})
	t.Cleanup(func() { artClient.Transport = was })
	return &asked
}

func artHarness(t *testing.T) *harness {
	t.Helper()
	h := newHarness(t, config.Config{CacheDir: t.TempDir()}, madeUpAniList)
	ctx := context.Background()
	if _, err := h.store.ImportList(ctx, madeUpShows(), nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	if err := h.store.KeepKeyArt(ctx, 101, "https://artworks.thetvdb.com/f.jpg"); err != nil {
		t.Fatal(err)
	}
	return h
}

func TestArtIsLoadedOnceAndSized(t *testing.T) {
	asked := pictureSite(t)
	h := artHarness(t)
	_, show := h.do(t, "GET", "/api/anime/101")
	art, _ := show["art"].(map[string]any)
	if art["kind"] != "key" {
		t.Fatalf("art = %v", show["art"])
	}
	url := art["url"].(string)

	var wait sync.WaitGroup
	for range 8 {
		wait.Go(func() { h.raw("127.0.0.1:1", url+"&w=300") })
	}
	wait.Wait()
	for w, width := range map[string]int{"300": 320, "320": 320, "600": 640, "1500": 1000, "": 1000} {
		rec := h.raw("127.0.0.1:1", url+"&w="+w)
		size, _, err := image.DecodeConfig(rec.Body)
		if err != nil || rec.Code != 200 || size.Width != width || size.Height != width/2 {
			t.Errorf("w=%q: %d, %dx%d, %v", w, rec.Code, size.Width, size.Height, err)
		}
		if rec.Header().Get("X-Yoru-Art") != "key" || !strings.Contains(rec.Header().Get("Cache-Control"), "immutable") {
			t.Errorf("w=%q headers = %v", w, rec.Header())
		}
	}
	if asked.Load() != 1 {
		t.Errorf("the picture was asked for %d times", asked.Load())
	}
	for target, code := range map[string]int{"/api/art/101?w=x": 400, "/api/art/0": 400, "/api/art/999": 404, "/api/art/103": 404} {
		if rec := h.raw("127.0.0.1:1", target); rec.Code != code {
			t.Errorf("%s: %d, want %d", target, rec.Code, code)
		}
	}
	if rec := h.raw("192.168.1.9:1", url); rec.Code == 200 {
		t.Error("an unpaired device got the picture")
	}
}

func TestArtFallsBackAndRemembersFailures(t *testing.T) {
	asked := pictureSite(t, "artworks.thetvdb.com")
	h := artHarness(t)
	for range 3 {
		rec := h.raw("127.0.0.1:1", "/api/art/101?w=320")
		if rec.Code != 200 || rec.Header().Get("X-Yoru-Art") != "banner" || strings.Contains(rec.Header().Get("Cache-Control"), "immutable") {
			t.Fatalf("%d %v", rec.Code, rec.Header())
		}
	}
	if asked.Load() != 2 {
		t.Errorf("asked %d times, want the broken one once and the banner once", asked.Load())
	}
}

func TestArtIsSoonTriedAgainWhenNobodyAnswered(t *testing.T) {
	status := 0
	was := artClient.Transport
	artClient.Transport = answerer(func(r *http.Request) (*http.Response, error) {
		if status == 0 {
			return nil, errors.New("no internet")
		}
		return &http.Response{StatusCode: status, Header: http.Header{}, Body: http.NoBody, Request: r}, nil
	})
	t.Cleanup(func() { artClient.Transport = was })
	h := artHarness(t)
	for code, most := range map[int]time.Duration{0: artUnanswered, http.StatusNotFound: artRefused} {
		status = code
		source := store.ArtSource{URL: fmt.Sprintf("https://s4.anilist.co/%d.jpg", code), Kind: store.ArtBanner}
		if _, err := h.server.artFile(source, 320); err == nil {
			t.Fatal("a picture from nowhere")
		}
		if left := time.Until(h.server.arts.paused[source.URL]); left > most || left < most/2 {
			t.Errorf("status %d: tried again in %v, want %v", code, left, most)
		}
	}
}

func TestArtSendsThePromisedPicture(t *testing.T) {
	pictureSite(t)
	h := artHarness(t)
	h.server.arts.offer(103, []store.ArtSource{{URL: "https://s4.anilist.co/new.jpg", Kind: store.ArtBanner}})
	if _, err := h.db.W.Exec(`UPDATE anime SET cover_url = 'https://s4.anilist.co/c.jpg' WHERE id = 103`); err != nil {
		t.Fatal(err)
	}
	for link, kind := range map[string]string{"https://s4.anilist.co/new.jpg": "banner", "https://s4.anilist.co/c.jpg": "cover"} {
		rec := h.raw("127.0.0.1:1", "/api/art/103?w=320&v="+store.ArtVersion(link))
		if rec.Header().Get("X-Yoru-Art") != kind || !strings.Contains(rec.Header().Get("Cache-Control"), "immutable") {
			t.Errorf("%s: %d %v", kind, rec.Code, rec.Header())
		}
	}
}

func TestPicturesLoadAFewAtATime(t *testing.T) {
	pictureSite(t)
	site := artClient.Transport
	var now, most atomic.Int32
	artClient.Transport = answerer(func(r *http.Request) (*http.Response, error) {
		for n, m := now.Add(1), most.Load(); n > m && !most.CompareAndSwap(m, n); m = most.Load() {
		}
		time.Sleep(20 * time.Millisecond)
		now.Add(-1)
		return site.RoundTrip(r)
	})
	h := artHarness(t)
	var wait sync.WaitGroup
	for i := range 40 {
		source := store.ArtSource{URL: fmt.Sprintf("https://s4.anilist.co/%d.jpg", i), Kind: store.ArtBanner}
		wait.Go(func() {
			if _, err := h.server.artFile(source, 320); err != nil {
				t.Error(err)
			}
		})
	}
	wait.Wait()
	if most.Load() > 6 {
		t.Errorf("%d pictures loaded at once", most.Load())
	}
}

func TestAveragingKeepsEvenColour(t *testing.T) {
	img := image.NewRGBA(image.Rect(0, 0, 192, 108))
	for y := range 108 {
		for x := range 192 {
			img.Set(x, y, color.RGBA{uint8(x), uint8(y), 90, 255})
		}
	}
	small := averaged(img, 128)
	if small.Rect.Dx() != 128 || small.Rect.Dy() != 72 {
		t.Fatalf("size %v", small.Rect)
	}
	for _, x := range []int{0, 1, 2, 63, 64, 127} {
		want := (float64(x)+0.5)*1.5 - 0.5
		got := small.RGBAAt(x, 30)
		if float64(got.R) < want-1 || float64(got.R) > want+1 || got.B != 90 || got.A != 255 {
			t.Errorf("column %d is %v, want red %v", x, got, want)
		}
	}
}

func TestOldPicturesLeaveFirst(t *testing.T) {
	dir := t.TempDir()
	for i := range 4 {
		path := filepath.Join(dir, fmt.Sprint(i))
		if err := os.WriteFile(path, make([]byte, 100), 0o600); err != nil {
			t.Fatal(err)
		}
		at := time.Now().Add(-time.Duration(10-i) * time.Hour)
		if err := os.Chtimes(path, at, at); err != nil {
			t.Fatal(err)
		}
	}
	sweepArt(dir, 250)
	left, _ := os.ReadDir(dir)
	if len(left) != 2 || left[0].Name() != "2" {
		t.Errorf("left %v", left)
	}
}

func TestUnmarkingSeveralCanBeUndone(t *testing.T) {
	h := madeUpServer(t)
	ctx := context.Background()
	unmark := func() any {
		res, body := h.postJSON(t, "/api/watched", map[string]any{"animeId": 102, "episode": 3, "through": 24, "watched": false, "undoable": true})
		if res.StatusCode != 200 || body["kept"] == nil || body["undo"] != nil {
			t.Fatalf("%d %v", res.StatusCode, body)
		}
		if e, _ := h.store.ListEntry(ctx, 102); e.Progress != 2 {
			t.Fatalf("progress %d", e.Progress)
		}
		return body["kept"]
	}
	undo := unmark()
	res, body := h.postJSON(t, "/api/watched", map[string]any{"animeId": 102, "episode": 3, "kept": undo})
	if e, _ := h.store.ListEntry(ctx, 102); res.StatusCode != 200 || e.Progress != 24 || e.Status != "COMPLETED" || e.Repeat != 1 {
		t.Fatalf("%d %v, entry %+v", res.StatusCode, body, e)
	}
	if res, _ = h.postJSON(t, "/api/watched", map[string]any{"animeId": 102, "episode": 3, "kept": undo}); res.StatusCode != http.StatusGone {
		t.Errorf("a second undo: %d", res.StatusCode)
	}
	undo = unmark()
	h.postJSON(t, "/api/watched", map[string]any{"animeId": 102, "episode": 5})
	if res, _ = h.postJSON(t, "/api/watched", map[string]any{"animeId": 102, "episode": 3, "kept": undo}); res.StatusCode != http.StatusConflict {
		t.Errorf("undo after another change: %d", res.StatusCode)
	}
	if e, _ := h.store.ListEntry(ctx, 102); e.Progress != 5 {
		t.Errorf("the later change was lost: %+v", e)
	}
	_, body = h.postJSON(t, "/api/watched", map[string]any{"animeId": 102, "episode": 5, "watched": false})
	if _, there := body["kept"]; there {
		t.Error("undo was sent without being asked for")
	}
}

func TestUndoListStaysSmall(t *testing.T) {
	var u undoList
	first := u.keep(undoStep{})
	for range undoSteps {
		u.keep(undoStep{})
	}
	if _, ok := u.take(first); ok || len(u.steps) != undoSteps {
		t.Errorf("%d steps kept", len(u.steps))
	}
}

func TestChangesAnswerWhenSomethingChanged(t *testing.T) {
	wait, tick := changesWait, changesTick
	changesWait, changesTick = 300*time.Millisecond, 20*time.Millisecond
	t.Cleanup(func() { changesWait, changesTick = wait, tick })
	h := madeUpServer(t)
	ctx := context.Background()

	_, first := h.do(t, "GET", "/api/changes")
	start := time.Now()
	_, same := h.do(t, "GET", "/api/changes?since="+first["mark"].(string))
	if took := time.Since(start); took < 250*time.Millisecond || same["mark"] != first["mark"] {
		t.Errorf("a quiet wait took %v", took)
	}
	for name, change := range map[string]func() error{
		"list":      func() error { return h.store.SetScore(ctx, 101, 55) },
		"upNext":    func() error { return h.store.ClearUpNext(ctx) },
		"settings":  func() error { return h.store.SetSetting(ctx, "home.order", `["season"]`) },
		"accounts":  func() error { return h.store.SetSetting(ctx, "anilist.user_name", "someone else") },
		"downloads": func() error { return h.store.EnqueueRelease(ctx, 102, 1, 5, "dd", "x") },
		"devices":   func() error { return h.store.RequestAccess(ctx, "phone", "Phone", "10.0.0.2") },
	} {
		time.Sleep(changesTick)
		_, before := h.do(t, "GET", "/api/changes")
		time.AfterFunc(60*time.Millisecond, func() {
			if err := change(); err != nil {
				t.Error(err)
			}
		})
		_, after := h.do(t, "GET", "/api/changes?since="+before["mark"].(string))
		was, now := before["marks"].(map[string]any), after["marks"].(map[string]any)
		for mark := range now {
			if (was[mark] != now[mark]) != (mark == name) {
				t.Errorf("after changing %s: %s went from %v to %v", name, mark, was[mark], now[mark])
			}
		}
	}
}

func TestASavedChangeIsToldRightAway(t *testing.T) {
	wait, tick := changesWait, changesTick
	changesWait, changesTick = 20*time.Second, 20*time.Second
	t.Cleanup(func() { changesWait, changesTick = wait, tick })
	h := madeUpServer(t)
	_, before := h.do(t, "GET", "/api/changes")
	for score := range 3 {
		saved := make(chan time.Time, 1)
		time.AfterFunc(50*time.Millisecond, func() {
			if err := h.store.SetScore(context.Background(), 101, 50+score); err != nil {
				t.Error(err)
			}
			saved <- time.Now()
		})
		_, after := h.do(t, "GET", "/api/changes?since="+before["mark"].(string))
		if took := time.Since(<-saved); took > 2*time.Second || after["mark"] == before["mark"] {
			t.Errorf("told after %v, mark %v then %v", took, before["mark"], after["mark"])
		}
		before = after
	}
}

func TestChangesSayWhenYoruCloses(t *testing.T) {
	h := madeUpServer(t)
	_, first := h.do(t, "GET", "/api/changes")
	ctx, stop := context.WithCancel(context.Background())
	req := httptest.NewRequest("GET", "/api/changes?since="+first["mark"].(string), nil).WithContext(ctx)
	req.RemoteAddr, req.Host = "127.0.0.1:1", "127.0.0.1:4321"
	rec := httptest.NewRecorder()
	time.AfterFunc(50*time.Millisecond, stop)
	h.handler.ServeHTTP(rec, req)
	if rec.Code != http.StatusServiceUnavailable || !strings.Contains(rec.Body.String(), "closing") {
		t.Errorf("%d %q", rec.Code, rec.Body.String())
	}
}

func TestLibraryAndHomeAnswers(t *testing.T) {
	h := madeUpServer(t)
	_, body := h.do(t, "GET", "/api/library/all")
	if body["total"] != 4.0 {
		t.Errorf("%v shows, want three on the list and one favourite", body["total"])
	}
	for value, code := range map[string]int{`["season","airing"]`: 200, "": 200, "[]": 200, "null": 400, "x": 400, `[1]`: 400, `[""]`: 400} {
		if res, _ := h.postJSON(t, "/api/prefs", map[string]any{"key": "home.folded", "value": value}); res.StatusCode != code {
			t.Errorf("home.folded %q: %d, want %d", value, res.StatusCode, code)
		}
	}
}
