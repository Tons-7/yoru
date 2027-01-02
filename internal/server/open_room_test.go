package server

import (
	"net/http"
	"net/http/httptest"
	"net/url"
	"testing"
)

func TestOnlyARoomLinkFromThisComputerOpensTheApp(t *testing.T) {
	const room = "https://some-room.trycloudflare.com/together/ab12cd?k=Se-cr_3t"
	fetched := func(link, from, dest, site string) string {
		r := httptest.NewRequest(http.MethodGet, "http://localhost:4321/open?url="+url.QueryEscape(link), nil)
		r.RemoteAddr = from
		for name, value := range map[string]string{"Sec-Fetch-Dest": dest, "Sec-Fetch-Site": site} {
			if value != "" {
				r.Header.Set(name, value)
			}
		}
		return roomToOpen(r)
	}
	ask := func(link, from, dest string) string { return fetched(link, from, dest, "") }
	if got := ask(room, "127.0.0.1:5000", "document"); got != room {
		t.Errorf("a room link gave %q", got)
	}
	if got := fetched(room, "127.0.0.1:5000", "empty", "same-origin"); got != room {
		t.Errorf("a room link through Yoru's service worker gave %q", got)
	}
	for name, got := range map[string]string{
		"another device":   ask(room, "192.168.1.9:5000", "document"),
		"a picture":        ask(room, "127.0.0.1:5000", "image"),
		"another site":     fetched(room, "127.0.0.1:5000", "empty", "cross-site"),
		"another port":     fetched(room, "127.0.0.1:5000", "empty", "same-site"),
		"another page":     ask("https://anilist.co/anime/21", "127.0.0.1:5000", "document"),
		"an argument":      ask("--quit", "127.0.0.1:5000", "document"),
		"more than a link": ask(room+" --quit", "127.0.0.1:5000", "document"),
	} {
		if got != "" {
			t.Errorf("%s opened %q", name, got)
		}
	}
}
