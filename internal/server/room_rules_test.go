package server

import (
	"context"
	"errors"
	"fmt"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"golang.org/x/net/websocket"

	"yoru/internal/config"
	"yoru/internal/tunnel"
)

func TestTheTunnelClosesOnceTheLastRoomEnds(t *testing.T) {
	was := tunnelEmptyCheck
	tunnelEmptyCheck = 10 * time.Millisecond
	t.Cleanup(func() { tunnelEmptyCheck = was })
	h := newHarness(t, config.Config{}, nil)
	s := h.server
	s.SetTunnel(tunnel.New(func() string { return "nothing" }, quiet))
	room, _ := openRoom(t, h)
	base, err := s.roomAddress()
	if err != nil {
		t.Fatal(err)
	}
	s.closeTunnelWhenEmpty()
	s.closeTunnelWhenEmpty()
	time.Sleep(60 * time.Millisecond)
	if res, err := http.Get(base + "/api/together/abc123?k=key"); err != nil || res.StatusCode != http.StatusOK {
		t.Fatalf("closed under an open room: %v", err)
	} else {
		res.Body.Close()
	}

	s.togetherMu.Lock()
	s.roomsOpening = 1
	delete(s.rooms, room.code)
	s.togetherMu.Unlock()
	time.Sleep(60 * time.Millisecond)
	s.roomMu.Lock()
	open := s.roomLn != nil
	s.roomMu.Unlock()
	if !open {
		t.Fatal("closed while a room was being opened")
	}

	s.togetherMu.Lock()
	s.roomsOpening = 0
	s.togetherMu.Unlock()
	until(t, "the room address to close", func() bool {
		s.togetherMu.Lock()
		defer s.togetherMu.Unlock()
		return !s.tunnelWatched
	})
	if res, err := http.Get(base + "/api/together/abc123?k=key"); err == nil {
		res.Body.Close()
		t.Fatal("the room address still answers")
	}
	if again, err := s.roomAddress(); err != nil || again == "" {
		t.Fatalf("a later room got %q, %v", again, err)
	}
	s.closeRoomAddress()
}

func seat(room *togetherRoom, id string, connected bool) *togetherMember {
	m := &togetherMember{ID: id, Name: id, Admitted: true, Connected: connected, token: id + "t",
		feeds: []chan []byte{make(chan []byte, 256)}}
	if !connected {
		m.gone, m.feeds = time.Now(), nil
	}
	room.members = append(room.members, m)
	return m
}

func dialRoom(t *testing.T, base, member, token string) *websocket.Conn {
	t.Helper()
	ws, err := websocket.Dial(strings.Replace(base, "http", "ws", 1)+"/api/together/abc123/socket?k=key&m="+member+"&t="+token, "", base)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { ws.Close() })
	ws.SetDeadline(time.Now().Add(5 * time.Second))
	return ws
}

func hears(t *testing.T, ws *websocket.Conn, kind string) string {
	t.Helper()
	for {
		var msg string
		if err := websocket.Message.Receive(ws, &msg); err != nil {
			t.Fatalf("no %s message arrived: %v", kind, err)
		}
		if strings.Contains(msg, `"type":"`+kind+`"`) {
			return msg
		}
	}
}

func TestANewConnectionOfASeatGetsEveryMessage(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	room, host := openRoom(t, h)
	host.Connected, host.feeds = false, nil
	srv := httptest.NewServer(h.handler)
	t.Cleanup(srv.Close)
	old := dialRoom(t, srv.URL, "host", "ht")
	hears(t, old, "room")
	fresh := dialRoom(t, srv.URL, "host", "ht")
	hears(t, fresh, "room")
	for i := range 6 {
		text := fmt.Sprintf("line %d", i)
		act(t, h, "host", "ht", fmt.Sprintf(`"type":"chat","text":%q`, text))
		for _, ws := range []*websocket.Conn{old, fresh} {
			if msg := hears(t, ws, "chat"); !strings.Contains(msg, text) {
				t.Fatalf("a connection heard %s, want %q", msg, text)
			}
		}
	}
	old.Close()
	until(t, "the old connection to end", func() bool {
		room.mu.Lock()
		defer room.mu.Unlock()
		return len(host.feeds) == 1
	})
	if !host.Connected {
		t.Fatal("the seat counts as away with its new connection open")
	}
}

func TestARoomGetsANewLinkOnceTheInternetReturns(t *testing.T) {
	was := reopenWait
	reopenWait = time.Millisecond
	t.Cleanup(func() { reopenWait = was })
	h := newHarness(t, config.Config{}, nil)
	room, host := openRoom(t, h)
	room.tunnelled, room.base = true, "https://old.trycloudflare.com"
	t.Cleanup(h.server.closeRoomAddress)
	tries := 0
	open := func(context.Context, string) (string, error) {
		if tries++; tries < 4 {
			return "", errors.New("no internet")
		}
		return "https://new.trycloudflare.com", nil
	}
	h.server.reopenRooms(open)
	if tries != 4 || len(host.feeds[0]) != 1 {
		t.Fatalf("%d tries and %d messages, want 4 tries and the new link", tries, len(host.feeds[0]))
	}
	if msg := string(<-host.feeds[0]); !strings.Contains(msg, "https://new.trycloudflare.com/together/abc123?k=key") {
		t.Fatalf("the host was told %s", msg)
	}
	h.server.reopenRooms(open)
	if len(host.feeds[0]) != 0 {
		t.Fatal("the same link was sent twice")
	}

	host.Connected, host.feeds, room.base = false, nil, "https://older.trycloudflare.com"
	h.server.reopenRooms(open)
	srv := httptest.NewServer(h.handler)
	t.Cleanup(srv.Close)
	if msg := hears(t, dialRoom(t, srv.URL, "host", "ht"), "link"); !strings.Contains(msg, "https://new.trycloudflare.com") {
		t.Fatalf("a host who was away heard %s", msg)
	}

	failing := func(context.Context, string) (string, error) {
		if tries++; tries > 8 {
			room.mu.Lock()
			room.ended = true
			room.mu.Unlock()
		}
		return "", errors.New("no internet")
	}
	h.server.reopenRooms(failing)
	h.server.reopenRooms(func(context.Context, string) (string, error) { return "", tunnel.ErrStopping })
}

func TestSomeonePresentHostsAfterTheHostLeaves(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	room, _ := openRoom(t, h)
	alex, sam := seat(room, "alex", false), seat(room, "sam", true)
	act(t, h, "host", "ht", `"type":"leave"`)
	if alex.Host || !sam.Host {
		t.Fatalf("Alex, who is away, hosts %v; Sam, who is watching, hosts %v", alex.Host, sam.Host)
	}
	act(t, h, "sam", "samt", `"type":"leave"`)
	if !alex.Host || room.ended {
		t.Fatalf("with nobody else left Alex hosts %v, ended %v", alex.Host, room.ended)
	}
}

func TestAHostWhoVanishedIsReplacedUntilTheyReturn(t *testing.T) {
	tick := roomTick
	roomTick = 10 * time.Millisecond
	t.Cleanup(func() { roomTick = tick })
	h := newHarness(t, config.Config{}, nil)
	room, host := openRoom(t, h)
	host.Connected, host.feeds, host.gone = false, nil, time.Now().Add(-time.Minute)
	sam := seat(room, "sam", false)
	srv := httptest.NewServer(h.handler)
	t.Cleanup(srv.Close)
	ws := dialRoom(t, srv.URL, "sam", "samt")
	hears(t, ws, "tick")
	hears(t, ws, "tick")
	hosts := func(m *togetherMember) bool {
		room.mu.Lock()
		defer room.mu.Unlock()
		return m.Host
	}
	if hosts(sam) {
		t.Fatal("the role was passed on after one minute")
	}
	room.mu.Lock()
	host.gone = time.Now().Add(-hostAway - time.Second)
	room.mu.Unlock()
	until(t, "Sam to host", func() bool { return hosts(sam) && !hosts(host) })
	hears(t, dialRoom(t, srv.URL, "host", "ht"), "room")
	if hosts(sam) || !hosts(host) {
		t.Fatal("the host came back and didn't get the room back")
	}
}

func TestARoomEndsWithItsLastMember(t *testing.T) {
	tick := roomTick
	roomTick = 10 * time.Millisecond
	t.Cleanup(func() { roomTick = tick })
	h := newHarness(t, config.Config{}, nil)
	room, _ := openRoom(t, h)
	knocking := seat(room, "alex", false)
	knocking.Admitted = false
	srv := httptest.NewServer(h.handler)
	t.Cleanup(srv.Close)
	ws := dialRoom(t, srv.URL, "alex", "alext")
	hears(t, ws, "pending")
	act(t, h, "host", "ht", `"type":"leave"`)
	var msg string
	for websocket.Message.Receive(ws, &msg) == nil {
	}
	until(t, "the one knocking to be let go", func() bool {
		room.mu.Lock()
		defer room.mu.Unlock()
		return !knocking.Connected
	})
	if code, _ := h.call(t, "POST", "/api/together/abc123/join?k=key", `{"name":"Kim"}`); code != http.StatusNotFound {
		t.Fatalf("joining a room everyone left answered %d", code)
	}
}

func TestSomeoneKnockingDoesNotKeepARoomOpen(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	room, host := openRoom(t, h)
	host.Connected, host.feeds, host.gone = false, nil, time.Now()
	room.empty = time.Now().Add(-9 * time.Minute)
	seat(room, "alex", false).Admitted = false
	srv := httptest.NewServer(h.handler)
	t.Cleanup(srv.Close)
	hears(t, dialRoom(t, srv.URL, "alex", "alext"), "pending")
	room.mu.Lock()
	kept := room.empty
	room.mu.Unlock()
	if kept.IsZero() || time.Since(kept) < 8*time.Minute {
		t.Fatal("a knock made an empty room count as used")
	}
}

func TestAKnockThatIsOverLeavesTheHostsScreen(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	room, host := openRoom(t, h)
	room.ask = true
	told := func(kind, id string) bool {
		found := false
		for len(host.feeds[0]) > 0 {
			msg := string(<-host.feeds[0])
			found = found || strings.Contains(msg, `"type":"`+kind+`"`) && strings.Contains(msg, `"member":"`+id+`"`)
		}
		return found
	}
	join := func(name string) *togetherMember {
		t.Helper()
		if code, _ := h.call(t, "POST", "/api/together/abc123/join?k=key", fmt.Sprintf(`{"name":%q}`, name)); code != http.StatusOK {
			t.Fatalf("%s joining answered %d", name, code)
		}
		return room.members[len(room.members)-1]
	}

	ann := join("Ann")
	if !told("knock", ann.ID) {
		t.Fatal("the host wasn't asked about Ann")
	}
	act(t, h, ann.ID, ann.token, `"type":"leave"`)
	if !told("unknock", ann.ID) {
		t.Error("Ann stopped waiting and the host still sees the request")
	}

	ben := join("Ben")
	ben.gone = time.Now().Add(-11 * time.Minute)
	kim := join("Kim")
	if !told("unknock", ben.ID) {
		t.Error("Ben gave up long ago and the host still sees the request")
	}

	act(t, h, "host", "ht", fmt.Sprintf(`"type":"admit","admit":%q,"allow":true`, kim.ID))
	act(t, h, kim.ID, kim.token, `"type":"leave"`)
	if told("unknock", kim.ID) {
		t.Error("someone in the room leaving counted as a request that is over")
	}
}

func TestAnUnusedRoomEndsByItself(t *testing.T) {
	t.Setenv("YORU_TOGETHER_LOCAL", "on")
	h := newHarness(t, config.Config{}, nil)
	code, made := h.call(t, "POST", "/api/together", `{"animeId":7,"episode":1,"infoHash":"`+madeHash("h")+`","title":"Show"}`)
	if code != http.StatusOK {
		t.Fatalf("opening a room answered %d %v", code, made)
	}
	room := h.server.rooms[made["code"].(string)]
	if room.empty.IsZero() || room.owner != made["member"] {
		t.Fatalf("a room nobody entered: empty %v, owner %q", room.empty, room.owner)
	}
	room.empty = room.empty.Add(-togetherIdle - time.Second)
	h.server.togetherMu.Lock()
	h.server.expireRooms()
	left := len(h.server.rooms)
	h.server.togetherMu.Unlock()
	if left != 0 {
		t.Fatal("a room nobody entered stays open")
	}
}

func TestStartAnywayIsNotUndoneByWhoeverIsStillLoading(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	room, _ := openRoom(t, h)
	seat(room, "alex", true)
	playing := func(when string, want bool) {
		t.Helper()
		if room.state.Playing != want || room.state.Waiting == want {
			t.Fatalf("%s: %+v, want playing %v", when, room.state, want)
		}
	}
	act(t, h, "host", "ht", `"type":"ready","ready":true`)
	act(t, h, "host", "ht", `"type":"play"`)
	playing("Alex loading", false)
	act(t, h, "host", "ht", `"type":"start"`)
	act(t, h, "alex", "alext", `"type":"ready","ready":false`)
	playing("started without Alex", true)
	act(t, h, "host", "ht", `"type":"pause","position":9`)
	act(t, h, "host", "ht", `"type":"play"`)
	playing("a pause and a play later", true)
	act(t, h, "alex", "alext", `"type":"ready","ready":true`)
	act(t, h, "alex", "alext", `"type":"ready","ready":false`)
	playing("Alex buffering after having been ready", false)
	act(t, h, "host", "ht", `"type":"start"`)
	act(t, h, "host", "ht", `"type":"seek","position":50`)
	act(t, h, "host", "ht", `"type":"ready","ready":true`)
	playing("everyone is waited for after a jump", false)
}

func TestARoomWithNobodyWatchingStaysPut(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	room, host := openRoom(t, h)
	act(t, h, "host", "ht", `"type":"play"`)
	act(t, h, "host", "ht", `"type":"browsing","browsing":true`)
	if room.state.Playing || !room.state.Waiting {
		t.Fatalf("the only one there went browsing: %+v", room.state)
	}
	act(t, h, "host", "ht", `"type":"browsing","browsing":false`)
	act(t, h, "host", "ht", `"type":"ready","ready":true`)
	if !room.state.Playing {
		t.Fatalf("back and ready: %+v", room.state)
	}

	act(t, h, "host", "ht", `"type":"seek","position":50`)
	host.Connected, host.feeds = false, nil
	done := make(chan struct{})
	close(done)
	followRoom(room, host, -1, done, func([]byte) bool { return true })
	if room.state.Playing || !room.state.Waiting || host.Connected {
		t.Fatalf("the only one there dropped off: %+v", room.state)
	}
}

func TestNotWaitingAnyMoreStartsAWaitingRoom(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	room, _ := openRoom(t, h)
	seat(room, "sam", true)
	act(t, h, "host", "ht", `"type":"play"`)
	if !room.state.Waiting {
		t.Fatalf("state = %+v, want the room waiting", room.state)
	}
	act(t, h, "host", "ht", `"type":"settings","wait":false`)
	if !room.state.Playing || room.state.Waiting {
		t.Fatalf("after turning waiting off: %+v", room.state)
	}
}

func TestTheRoomPageGivesTheAddressItWasOpenedWith(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	openRoom(t, h)
	page := func(headers map[string]string) string {
		req := httptest.NewRequest("GET", "http://192.168.1.5:4321/together/abc123?k=key", nil)
		for name, value := range headers {
			req.Header.Set(name, value)
		}
		rec := httptest.NewRecorder()
		h.server.togetherPage(rec, req)
		return rec.Body.String()
	}
	if body := page(nil); !strings.Contains(body, `<code id="link">http://192.168.1.5:4321/together/abc123?k=key</code>`) {
		t.Error("opened over plain http, the page shows another address")
	}
	if body := page(map[string]string{"Cf-Connecting-Ip": "1.2.3.4"}); !strings.Contains(body, `<code id="link">https://192.168.1.5:4321/`) {
		t.Error("opened through the tunnel, the link is not https")
	}
	body := page(nil)
	for _, want := range []string{`(hover:none) and (pointer:coarse)`, `class="open computer"`, `execCommand('copy')`} {
		if !strings.Contains(body, want) {
			t.Errorf("the page lacks %s", want)
		}
	}
}

func TestAGuestTakesBackOnlyTheirOwnPick(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	room, _ := openRoom(t, h)
	for _, id := range []string{"ann", "ben"} {
		room.members = append(room.members, &togetherMember{ID: id, Name: id, Admitted: true, Connected: true, token: id + "t"})
	}
	if code, out := act(t, h, "ann", "annt", `"type":"suggest","animeId":7,"episode":2,"title":"Show"`); code != http.StatusOK || len(room.picks) != 1 {
		t.Fatalf("suggest: %d %v, picks %+v", code, out, room.picks)
	}
	pick := room.picks[0].ID
	act(t, h, "ben", "bent", fmt.Sprintf(`"type":"unsuggest","pick":%d`, pick))
	if len(room.picks) != 1 {
		t.Fatal("a guest removed someone else's pick")
	}
	act(t, h, "ann", "annt", fmt.Sprintf(`"type":"unsuggest","pick":%d`, pick))
	if len(room.picks) != 0 {
		t.Fatal("a guest could not take back their own pick")
	}
}

func TestPicturesOfThoseWaiting(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	room, _ := openRoom(t, h)
	room.ask = true
	room.members = append(room.members, &togetherMember{ID: "knocking", Name: "Ann", token: "at",
		pictured: "image/png", portrait: []byte("png")})
	get := func(member, key string) (int, http.Header) {
		code, header, _ := h.fetch(t, "GET", "/api/together/abc123/avatar/"+member+"?k="+key)
		return code, header
	}
	code, header := get("knocking", "key")
	if code != http.StatusOK || header.Get("Content-Type") != "image/png" || header.Get("X-Content-Type-Options") != "nosniff" {
		t.Errorf("the host sees who knocks: %d %v", code, header)
	}
	if code, _ := get("knocking", "wrong"); code != http.StatusNotFound {
		t.Errorf("without the room's key: %d", code)
	}
	if code, _ := get("host", "key"); code != http.StatusNotFound {
		t.Errorf("a member with no picture: %d", code)
	}
	_, view := h.call(t, "GET", "/api/together/abc123?k=key", "")
	if members := view["members"].([]any); len(members) != 1 {
		t.Errorf("the room names %d members, want those waiting left out", len(members))
	}
}
