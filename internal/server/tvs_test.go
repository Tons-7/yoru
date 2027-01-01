package server

import (
	"context"
	"encoding/json"
	"fmt"
	"log/slog"
	"net"
	"net/http"
	"strings"
	"sync"
	"testing"
	"time"

	"yoru/internal/library"
	"yoru/internal/tv"
)

type stubTV struct {
	mu    sync.Mutex
	state tv.State
	items []tv.Item
	style string
	did   []string
	over  chan struct{}
}

func (f *stubTV) State() tv.State {
	f.mu.Lock()
	defer f.mu.Unlock()
	return f.state
}

func (f *stubTV) set(state tv.State) {
	f.mu.Lock()
	defer f.mu.Unlock()
	if f.state.Phase.Over() {
		return
	}
	if f.state = state; state.Phase.Over() {
		close(f.over)
	}
}

func (f *stubTV) note(format string, args ...any) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.did = append(f.did, fmt.Sprintf(format, args...))
	return nil
}

func (f *stubTV) SetPlaying(_ context.Context, playing bool) error { return f.note("playing %v", playing) }
func (f *stubTV) Seek(_ context.Context, to float64) error         { return f.note("seek %v", to) }
func (f *stubTV) SetVolume(_ context.Context, to float64) error    { return f.note("volume %v", to) }
func (f *stubTV) Stop(context.Context) error                       { f.Leave(); return f.note("stop") }
func (f *stubTV) Done() <-chan struct{}                            { return f.over }
func (f *stubTV) Leave() {
	state := f.State()
	state.Phase = tv.Left
	f.set(state)
}

func tvHarness(t *testing.T) (*harness, chan *stubTV) {
	t.Helper()
	was := tvSavesEvery
	tvSavesEvery = 20 * time.Millisecond
	t.Cleanup(func() { tvSavesEvery = was })
	h, _ := streamHarness(t)
	h.server.playback = library.NewPlayback(h.store, nil, nil, nil, t.TempDir(), slog.New(slog.DiscardHandler))
	plays := make(chan *stubTV, 4)
	h.server.tvs.find = func(context.Context) []tv.Device {
		return []tv.Device{
			{ID: "cast-1", Name: "Living room", Kind: tv.Cast, Address: "127.0.0.1:8009"},
			{ID: "dlna-1", Name: "Bedroom", Kind: tv.DLNA, Address: "127.0.0.1:80"},
		}
	}
	h.server.tvs.play = func(_ tv.Device, items []tv.Item, style json.RawMessage) tv.Remote {
		f := &stubTV{items: items, style: string(style), over: make(chan struct{}),
			state: tv.State{Phase: tv.Loading, Key: items[0].Key, At: items[0].At, Volume: 0.3}}
		plays <- f
		return f
	}
	t.Cleanup(func() {
		for _, id := range []string{"cast-1", "dlna-1"} {
			if play := h.server.tvs.playing(id); play != nil {
				play.leave()
				<-play.ctx.Done()
			}
		}
	})
	return h, plays
}

func started(t *testing.T, plays chan *stubTV) *stubTV {
	t.Helper()
	select {
	case f := <-plays:
		return f
	case <-time.After(30 * time.Second):
		t.Fatal("nothing reached the TV")
		return nil
	}
}

func soon(t *testing.T, what string, is func() bool) {
	t.Helper()
	for end := time.Now().Add(10 * time.Second); time.Now().Before(end); time.Sleep(10 * time.Millisecond) {
		if is() {
			return
		}
	}
	t.Fatalf("never happened: %s", what)
}

func (h *harness) resumes(t *testing.T, episode int) float64 {
	t.Helper()
	at, err := h.store.ResumeAt(t.Context(), 1, epKey(episode))
	if err != nil {
		t.Fatal(err)
	}
	return at
}

func TestTVsAreListedAndPlayAnEpisode(t *testing.T) {
	h, plays := tvHarness(t)
	h.store.SetSetting(t.Context(), "playback.autonext", "true")
	_, list := h.call(t, "GET", "/api/tv", "")
	if found, _ := list["tvs"].([]any); list["reachable"] != true || len(found) != 2 {
		t.Fatalf("list = %v", list)
	}
	if code, _ := h.call(t, "GET", "/api/tv/cast-1", ""); code != http.StatusNotFound {
		t.Errorf("an idle TV answered %d", code)
	}

	code, now := h.call(t, "POST", "/api/tv/cast-1/play",
		`{"animeId":1,"episode":1,"at":5,"sub":"eng","look":"yellow","scale":1.25,"next":true}`)
	if code != http.StatusOK || now["phase"] != "connecting" || now["title"] != "Show" || now["episode"] != 1.0 || now["at"] != 5.0 {
		t.Fatalf("play answered %d %v", code, now)
	}
	remote := started(t, plays)
	first := remote.items[0]
	if first.At != 5 || first.Key != "1-1" || first.Track == nil || first.Track.Language != "eng" || len(remote.items) < 2 {
		t.Errorf("sent %d items, first %+v", len(remote.items), first)
	}
	if !strings.Contains(remote.style, `"fontScale":1.25`) || !strings.Contains(remote.style, "#FFFF00FF") {
		t.Errorf("style = %s", remote.style)
	}
	if !strings.HasPrefix(first.URL, "http://127.0.0.1:") {
		t.Errorf("url = %s", first.URL)
	}
	_, path, _ := strings.Cut(strings.TrimPrefix(first.URL, "http://"), "/")
	if code, _, body := h.fetch(t, "GET", "/"+path); code != http.StatusOK || !strings.HasPrefix(string(body), "#EXTM3U") {
		t.Errorf("the TV's link answered %d", code)
	}

	remote.set(tv.State{Phase: tv.Playing, Key: "1-1", At: 300, Length: 1400, Volume: 0.3})
	soon(t, "the place is saved", func() bool { return h.resumes(t, 1) == 300 })
	if !h.server.onAPage(1, 1) {
		t.Error("the episode on the TV isn't known to be playing")
	}
	for _, one := range []string{`{"what":"pause"}`, `{"what":"seek","to":99999}`, `{"what":"volume","to":0.5}`} {
		if code, _ := h.call(t, "POST", "/api/tv/cast-1/do", one); code != http.StatusOK {
			t.Errorf("%s answered %d", one, code)
		}
	}
	remote.mu.Lock()
	if did := strings.Join(remote.did, ", "); did != "playing false, seek 1400, volume 0.5" {
		t.Errorf("the TV did %s", did)
	}
	remote.mu.Unlock()

	for range 8 {
		if _, err := h.server.savePosition(t.Context(), 1, 1, 300, 1400, 120); err != nil {
			t.Fatal(err)
		}
	}
	remote.set(tv.State{Phase: tv.Playing, Key: "1-2", At: 200, Length: 1400, Volume: 0.3})
	soon(t, "the next episode is saved", func() bool { return h.resumes(t, 2) == 200 })
	if done, _ := h.store.WatchedEpisodes(t.Context(), 1); !done[1] {
		t.Error("the finished episode isn't watched")
	}
	if code, _ := h.call(t, "POST", "/api/tv/cast-1/do", `{"what":"stop"}`); code != http.StatusOK {
		t.Errorf("stop answered %d", code)
	}
	soon(t, "it is off the TV", func() bool { return !h.server.onAPage(1, 2) })
	if _, now := h.call(t, "GET", "/api/tv/cast-1", ""); now["phase"] != "left" || now["at"] != 200.0 {
		t.Errorf("after the stop: %v", now)
	}
}

func TestATVWithoutCastGetsTheFileItself(t *testing.T) {
	h, plays := tvHarness(t)
	if code, _ := h.call(t, "POST", "/api/tv/dlna-1/play", `{"animeId":1,"episode":1,"at":2}`); code != http.StatusOK {
		t.Fatalf("play answered %d", code)
	}
	remote := started(t, plays)
	item := remote.items[0]
	if item.Type != "video/x-matroska" || !strings.HasSuffix(item.URL, "/Show%20-%2001.mkv") || item.At != 2 || item.Track != nil {
		t.Fatalf("item = %+v", item)
	}
	_, path, _ := strings.Cut(strings.TrimPrefix(item.URL, "http://"), "/")
	if code, _, body := h.fetch(t, "GET", "/"+path); code != http.StatusOK || len(body) < 1000 {
		t.Errorf("the file answered %d with %d bytes", code, len(body))
	}
}

func TestAirPlayRunsInTheAppOnThisMac(t *testing.T) {
	h, _ := tvHarness(t)
	h.server.tvs.play = tv.Play
	h.server.tvs.home = func() (net.IP, bool) { return net.IPv4(127, 0, 0, 1), true }
	if _, idle := h.call(t, "POST", "/api/tv/airplay/told", `{}`); idle["over"] != true {
		t.Fatalf("with nothing playing: %v", idle)
	}
	if code, now := h.call(t, "POST", "/api/tv/airplay/play", `{"animeId":1,"episode":1,"at":2,"sub":"auto"}`); code != http.StatusOK || now["phase"] != "connecting" {
		t.Fatalf("play answered %d, %v", code, now)
	}
	address := ""
	soon(t, "an address for the app", func() bool {
		_, orders := h.call(t, "POST", "/api/tv/airplay/told", `{}`)
		address, _ = orders["url"].(string)
		return address != "" && orders["at"] == 2.0
	})
	_, path, _ := strings.Cut(strings.TrimPrefix(address, "http://"), "/")
	code, _, body := h.fetch(t, "GET", "/"+path)
	if code != http.StatusOK || !strings.HasSuffix(path, "/master.m3u8") || !strings.Contains(string(body), "playlist.m3u8") {
		t.Errorf("%s answered %d: %s", path, code, body)
	}
	told := fmt.Sprintf(`{"key":%q,"phase":"playing","at":200,"length":1400,"volume":0.5}`, sessionID(1, 1))
	h.call(t, "POST", "/api/tv/airplay/told", told)
	if _, now := h.call(t, "GET", "/api/tv/airplay", ""); now["phase"] != "playing" || now["length"] != 1400.0 || now["name"] != "your TV" {
		t.Errorf("now %v", now)
	}
	h.call(t, "POST", "/api/tv/airplay/do", `{"what":"pause"}`)
	if _, orders := h.call(t, "POST", "/api/tv/airplay/told", told); !strings.Contains(fmt.Sprint(orders["orders"]), "pause") {
		t.Errorf("the pause never reached the app: %v", orders)
	}
	h.call(t, "POST", "/api/tv/airplay/do", `{"what":"stop"}`)
	if _, orders := h.call(t, "POST", "/api/tv/airplay/told", told); orders["over"] != true {
		t.Errorf("after the stop: %v", orders)
	}
	soon(t, "the place is saved", func() bool { return h.resumes(t, 1) >= 200 })
}

func TestANewEpisodeOnTheSameTVTakesOver(t *testing.T) {
	h, plays := tvHarness(t)
	h.call(t, "POST", "/api/tv/dlna-1/play", `{"animeId":1,"episode":1}`)
	first := started(t, plays)
	h.call(t, "POST", "/api/tv/dlna-1/play", `{"animeId":1,"episode":1,"at":9}`)
	second := started(t, plays)
	if first.State().Phase != tv.Left || second.State().Phase.Over() {
		t.Errorf("first %v, second %v", first.State().Phase, second.State().Phase)
	}
}

func TestAnEpisodeThatCannotOpenSaysWhy(t *testing.T) {
	h, _ := tvHarness(t)
	h.server.tvs.find = func(context.Context) []tv.Device {
		return []tv.Device{{ID: "cast-2", Name: "Lost", Kind: tv.Cast, Address: "1:2:3"}}
	}
	h.call(t, "POST", "/api/tv/cast-2/play", `{"animeId":1,"episode":1}`)
	soon(t, "a reason", func() bool {
		_, now := h.call(t, "GET", "/api/tv/cast-2", "")
		return now["phase"] == "failed" && now["problem"] == errTVGone.Error()
	})
}

func TestTVsAreOnlyForPeopleAtHome(t *testing.T) {
	h, _ := tvHarness(t)
	h.server.rebind = func(string) error { return nil }
	h.server.tvs.find = func(context.Context) []tv.Device {
		t.Error("looked for TVs that can't reach Yoru")
		return nil
	}
	if _, list := h.call(t, "GET", "/api/tv", ""); list["reachable"] != false {
		t.Errorf("list = %v", list)
	}
	if code, _ := h.call(t, "POST", "/api/tv/cast-1/play", `{"animeId":1,"episode":1}`); code != http.StatusConflict {
		t.Errorf("play answered %d", code)
	}
	if !awayFromHome("8.8.8.8") || awayFromHome("192.168.1.5") {
		t.Error("home and away are mixed up")
	}
}
