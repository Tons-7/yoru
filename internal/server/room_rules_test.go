package server

import (
	"fmt"
	"net/http"
	"testing"
	"time"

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

func TestAGuestTakesBackOnlyTheirOwnPick(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	room, _ := openRoom(t, h)
	for _, id := range []string{"ann", "ben"} {
		room.members = append(room.members, &togetherMember{ID: id, Name: id, Admitted: true, Connected: true, token: id + "t",
			events: make(chan []byte, 256)})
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
		pictured: "image/png", portrait: []byte("png"), events: make(chan []byte, 4)})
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
