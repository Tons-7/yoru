package engine

import (
	"net/http"
	"testing"

	"yoru/internal/torrent"
)

func TestEngineAPIRefusesBrowsersAndStrangers(t *testing.T) {
	f := newFixture(t)
	base := "http://" + f.engine.Addr()
	ask := func(path string, headers map[string]string) int {
		req, _ := http.NewRequest(http.MethodGet, base+path, nil)
		for k, v := range headers {
			req.Header.Set(k, v)
		}
		res, err := http.DefaultClient.Do(req)
		if err != nil {
			t.Fatal(err)
		}
		res.Body.Close()
		return res.StatusCode
	}
	if code := ask("/torrents", nil); code != http.StatusForbidden {
		t.Errorf("no secret: %d, want 403", code)
	}
	if code := ask("/torrents", map[string]string{torrent.SecretHeader: "wrong"}); code != http.StatusForbidden {
		t.Errorf("wrong secret: %d, want 403", code)
	}
	if code := ask("/torrents", map[string]string{torrent.SecretHeader: f.engine.secret, "Origin": "http://evil"}); code != http.StatusForbidden {
		t.Errorf("a browser with the secret: %d, want 403", code)
	}
	if code := ask("/torrents", map[string]string{torrent.SecretHeader: f.engine.secret}); code != http.StatusOK {
		t.Errorf("Yoru's own client: %d, want 200", code)
	}
	if code := ask("/torrents/99/stream/0", nil); code != http.StatusNotFound {
		t.Errorf("a player's stream read: %d, want 404", code)
	}
	if code := ask("/torrents/99/stream/0", map[string]string{"Sec-Fetch-Mode": "no-cors"}); code != http.StatusForbidden {
		t.Errorf("a browser's stream read: %d, want 403", code)
	}
	f.engine.opts.CloseStreams = true
	if code := ask("/torrents/99/stream/0", nil); code != http.StatusForbidden {
		t.Errorf("closed streams without the secret: %d, want 403", code)
	}
	if code := ask("/torrents/99/stream/0", map[string]string{torrent.SecretHeader: f.engine.secret}); code != http.StatusNotFound {
		t.Errorf("closed streams with the secret: %d, want 404", code)
	}
}

func TestTheClientSignsOnlyForItsOwnEngine(t *testing.T) {
	client := torrent.NewClient("http://127.0.0.1:1").WithSecret("k")
	for address, want := range map[string]string{"http://127.0.0.1:1/x": "k", "http://127.0.0.1:2/x": ""} {
		req, _ := http.NewRequest(http.MethodGet, address, nil)
		client.Sign(req)
		if got := req.Header.Get(torrent.SecretHeader); got != want {
			t.Errorf("%s: %q, want %q", address, got, want)
		}
	}
}
