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
	"sync/atomic"
	"testing"
	"time"

	"yoru/internal/library"
	"yoru/internal/transcode"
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

func (f *stubTV) SetPlaying(_ context.Context, playing bool) error {
	return f.note("playing %v", playing)
}
func (f *stubTV) Seek(_ context.Context, to float64) error      { return f.note("seek %v", to) }
func (f *stubTV) SetVolume(_ context.Context, to float64) error { return f.note("volume %v", to) }
func (f *stubTV) Stop(context.Context) error                    { f.Leave(); return f.note("stop") }
func (f *stubTV) Done() <-chan struct{}                         { return f.over }
func (f *stubTV) RenewTrack(_ context.Context, key, url string) error {
	return f.note("renew %s %v", key, strings.HasSuffix(url, "/sub-auto.vtt?v=2"))
}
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

func TestATVGetsTheRestOfTheSubtitlesOnce(t *testing.T) {
	h, plays := tvHarness(t)
	var whole atomic.Bool
	h.server.tvs.grow = func(context.Context, string, string) bool { return !whole.Load() }
	if code, _ := h.call(t, "POST", "/api/tv/cast-1/play", `{"animeId":1,"episode":1,"sub":"eng"}`); code != http.StatusOK {
		t.Fatalf("play answered %d", code)
	}
	remote := started(t, plays)
	remote.set(tv.State{Phase: tv.Playing, Key: "1-1", At: 30, Length: 1400})
	renewed := func() string {
		remote.mu.Lock()
		defer remote.mu.Unlock()
		return strings.Join(remote.did, ", ")
	}
	soon(t, "the card says more is coming", func() bool {
		_, now := h.call(t, "GET", "/api/tv/cast-1", "")
		return now["growing"] == true
	})
	if did := renewed(); did != "" {
		t.Errorf("before it was all here the TV did %s", did)
	}
	whole.Store(true)
	soon(t, "the rest is sent", func() bool { return renewed() != "" })
	soon(t, "the card is quiet again", func() bool {
		_, now := h.call(t, "GET", "/api/tv/cast-1", "")
		return now["growing"] == nil
	})
	time.Sleep(5 * tvSavesEvery)
	if did := renewed(); did != "renew 1-1 true" {
		t.Errorf("the TV did %s", did)
	}
}

func TestTheTVKeepsWhatWasPickedByHand(t *testing.T) {
	one, two := 1, 7
	pick := tvPick{Lang: "eng", Track: &two, Sound: &one, Delay: -1.5}
	if got := readTVPick(pick.String()); got.Lang != "eng" || *got.Track != 7 || *got.Sound != 1 || got.Delay != -1.5 {
		t.Errorf("read back %+v from %q", got, pick)
	}
	if plain := (tvPick{Lang: "eng"}).String(); plain != "eng" {
		t.Errorf("a plain language became %q", plain)
	}
	tracks := []transcode.Stream{{Index: 3, Language: "eng"}, {Index: 7, Language: "eng"}, {Index: 9, Language: "fre"}}
	for _, c := range []struct {
		lang  string
		track int
		ok    bool
	}{{"eng", 7, true}, {"auto", 9, true}, {"eng", 9, false}, {"eng", 40, false}} {
		if got, ok := (tvPick{Lang: c.lang, Track: &c.track}).in(tracks); ok != c.ok || ok && got != c.track {
			t.Errorf("track %d as %s: %d, %v", c.track, c.lang, got, ok)
		}
	}

	h, plays := tvHarness(t)
	h.store.SetSetting(t.Context(), "playback.autonext", "true")
	h.call(t, "POST", "/api/tv/cast-1/play", `{"animeId":1,"episode":1,"sub":"eng","sound":1,"delay":2.5,"next":true}`)
	remote := started(t, plays)
	_, path, _ := strings.Cut(strings.TrimPrefix(remote.items[0].Track.URL, "http://"), "/")
	code, _, late := h.fetch(t, "GET", "/"+path+"?v=2")
	_, _, onTime := h.fetch(t, "GET", "/"+path+"?delay=0")
	if code != http.StatusOK || !strings.Contains(string(late), "-->") || string(late) == string(onTime) {
		t.Errorf("the timing was lost: %d\n%s\n%s", code, late, onTime)
	}
	if remote.items[0].Track.Language != "eng" || strings.Contains(remote.items[1].Track.URL, "~") {
		t.Errorf("track %+v", remote.items[0].Track)
	}
	opened := h.server.tvOpens[tvKey(1, 1, "eng~delay=2.5&sound=1", "")]
	session, live := h.server.streams.Get(opened.id)
	if !live || session.AudioTrack() != 1 {
		t.Error("the picked sound was lost")
	}
	_, now := h.call(t, "GET", "/api/tv/cast-1", "")
	sounds, _ := now["sounds"].([]any)
	words, _ := now["words"].([]any)
	if len(sounds) != 2 || now["sound"] != sounds[1].(map[string]any)["index"] || len(words) != 1 || now["word"] != words[0].(map[string]any)["index"] || now["delay"] != 2.5 {
		t.Errorf("the card knows %v", now)
	}
}

func TestATVThatNeedsTheConverterSaysSo(t *testing.T) {
	h, _ := tvHarness(t)
	h.server.streams = transcode.NewManager("no-ffmpeg", "no-ffprobe", t.TempDir(), "", slog.New(slog.DiscardHandler))
	_, list := h.call(t, "GET", "/api/tv", "")
	for _, one := range list["tvs"].([]any) {
		shown := one.(map[string]any)
		if (shown["cannot"] != nil) != (shown["kind"] == string(tv.Cast)) {
			t.Errorf("shown %v", shown)
		}
	}
	if code, _ := h.call(t, "POST", "/api/tv/cast-1/play", `{"animeId":1,"episode":1}`); code != http.StatusConflict {
		t.Errorf("play answered %d", code)
	}
}

func TestATVWithoutCastGetsTheFileItself(t *testing.T) {
	h, plays := tvHarness(t)
	if code, _ := h.call(t, "POST", "/api/tv/dlna-1/play", `{"animeId":1,"episode":1,"at":2}`); code != http.StatusOK {
		t.Fatalf("play answered %d", code)
	}
	remote := started(t, plays)
	item := remote.items[0]
	if item.Length < 19 || item.Length > 21 {
		t.Errorf("length = %v", item.Length)
	}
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
	h.server.tvMu.Lock()
	h.server.tvOpens[tvKey(1, 1, "off", "")] = &tvOpen{done: make(chan struct{})}
	h.server.tvMu.Unlock()
	h.call(t, "POST", "/api/tv/airplay/play", `{"animeId":1,"episode":1,"at":2,"sub":"off"}`)
	if _, orders := h.call(t, "POST", "/api/tv/airplay/told", `{}`); orders["url"] != "" || orders["over"] == true {
		t.Errorf("while the new choice opens: %v", orders)
	}
	h.server.tvMu.Lock()
	close(h.server.tvOpens[tvKey(1, 1, "off", "")].done)
	delete(h.server.tvOpens, tvKey(1, 1, "off", ""))
	h.server.tvMu.Unlock()
	h.call(t, "POST", "/api/tv/airplay/play", `{"animeId":1,"episode":1,"at":2,"sub":"auto"}`)
	soon(t, "the address once it is open again", func() bool {
		_, orders := h.call(t, "POST", "/api/tv/airplay/told", `{}`)
		return orders["url"] != ""
	})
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

func (f *stubTV) done() string {
	f.mu.Lock()
	defer f.mu.Unlock()
	return strings.Join(f.did, ", ")
}

func TestStopReachesTheTVWhileTheNextEpisodeOpens(t *testing.T) {
	h, plays := tvHarness(t)
	h.call(t, "POST", "/api/tv/cast-1/play", `{"animeId":1,"episode":1}`)
	first := started(t, plays)
	first.set(tv.State{Phase: tv.Playing, Key: "1-1", At: 300, Length: 1400})
	h.server.tvMu.Lock()
	h.server.tvOpens[tvKey(1, 2, "", "")] = &tvOpen{done: make(chan struct{})}
	h.server.tvMu.Unlock()
	for range 2 {
		if _, now := h.call(t, "POST", "/api/tv/cast-1/play", `{"animeId":1,"episode":2}`); now["phase"] != "connecting" || now["episode"] != 2.0 {
			t.Fatalf("while it opens: %v", now)
		}
	}
	first.set(tv.State{Phase: tv.Playing, Key: "1-1", At: 420, Length: 1400})
	soon(t, "the place in the first is still saved", func() bool { return h.resumes(t, 1) == 420 })
	if first.done() != "" || first.State().Phase.Over() {
		t.Fatalf("the first was let go too early: %s", first.done())
	}
	if code, _ := h.call(t, "POST", "/api/tv/cast-1/do", `{"what":"stop"}`); code != http.StatusOK || first.done() != "stop" {
		t.Errorf("stop answered %d and the TV did %q", code, first.done())
	}
	if _, now := h.call(t, "GET", "/api/tv/cast-1", ""); now["phase"] != "left" {
		t.Errorf("after the stop: %v", now)
	}
	select {
	case <-plays:
		t.Error("the next episode still reached the TV")
	case <-time.After(5 * tvSavesEvery):
	}
}

func TestAnEpisodeThatCannotOpenStopsTheOneBefore(t *testing.T) {
	h, plays := tvHarness(t)
	h.call(t, "POST", "/api/tv/cast-1/play", `{"animeId":1,"episode":1}`)
	first := started(t, plays)
	first.set(tv.State{Phase: tv.Playing, Key: "1-1", At: 300, Length: 1400})
	h.server.tvs.find = func(context.Context) []tv.Device {
		return []tv.Device{{ID: "cast-1", Name: "Living room", Kind: tv.Cast, Address: "1:2:3"}}
	}
	h.call(t, "GET", "/api/tv", "")
	h.call(t, "POST", "/api/tv/cast-1/play", `{"animeId":1,"episode":2}`)
	soon(t, "the TV is stopped", func() bool { return first.done() == "stop" })
	if _, now := h.call(t, "GET", "/api/tv/cast-1", ""); now["phase"] != "failed" {
		t.Errorf("after the failure: %v", now)
	}
}

func TestTheFirstSoundComesBackOnATV(t *testing.T) {
	h, plays := tvHarness(t)
	heard := func(sound int) any {
		t.Helper()
		h.call(t, "POST", "/api/tv/cast-1/play", fmt.Sprintf(`{"animeId":1,"episode":1,"sub":"eng","sound":%d}`, sound))
		started(t, plays)
		_, now := h.call(t, "GET", "/api/tv/cast-1", "")
		sounds, _ := now["sounds"].([]any)
		if len(sounds) != 2 {
			t.Fatalf("the card knows %v", now)
		}
		for at, one := range sounds {
			if one.(map[string]any)["index"] == now["sound"] {
				return at
			}
		}
		return nil
	}
	for _, sound := range []int{0, 1, 0, 1} {
		if got := heard(sound); got != sound {
			t.Errorf("asked for sound %d, the TV plays %v", sound, got)
		}
	}
}

func TestTheNextEpisodesSubtitlesAreCheckedOnceItPlays(t *testing.T) {
	h, plays := tvHarness(t)
	h.store.SetSetting(t.Context(), "playback.autonext", "true")
	var whole atomic.Bool
	h.server.tvs.grow = func(_ context.Context, key, _ string) bool { return key == "1-2" && !whole.Load() }
	h.call(t, "POST", "/api/tv/cast-1/play", `{"animeId":1,"episode":1,"sub":"eng","next":true}`)
	remote := started(t, plays)
	remote.set(tv.State{Phase: tv.Playing, Key: "1-1", At: 30, Length: 1400})
	time.Sleep(3 * tvSavesEvery)
	remote.set(tv.State{Phase: tv.Loading, Key: "1-2", Length: 1400})
	time.Sleep(5 * tvSavesEvery)
	remote.set(tv.State{Phase: tv.Playing, Key: "1-2", At: 3, Length: 1400})
	soon(t, "the card says more is coming", func() bool {
		_, now := h.call(t, "GET", "/api/tv/cast-1", "")
		return now["growing"] == true
	})
	whole.Store(true)
	soon(t, "the rest is sent", func() bool { return remote.done() == "renew 1-2 true" })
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
