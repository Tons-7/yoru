package library

import (
	"io"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

	"yoru/internal/torrent"
)

func TestAPausedEpisodeOfAPackIsNotWhole(t *testing.T) {
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch {
		case r.URL.Path == "/torrents":
			io.WriteString(w, `{"torrents":[{"id":50,"info_hash":"`+otherHash+`","name":"pack"}]}`)
		case strings.HasSuffix(r.URL.Path, "/stats/v1"):
			io.WriteString(w, `{"state":"live","finished":true,"progress_bytes":10,"total_bytes":10}`)
		case r.URL.Path == "/torrents/50/files/1/ranges":
			io.WriteString(w, `{"length":100,"ranges":[{"from":0,"to":100}]}`)
		case r.URL.Path == "/torrents/50/files/2/ranges":
			io.WriteString(w, `{"length":100,"ranges":[{"from":0,"to":40},{"from":60,"to":100}]}`)
		default:
			http.NotFound(w, r)
		}
	}))
	t.Cleanup(srv.Close)
	_, st := pausableQueue(t)
	c := NewCache(st, torrent.NewClient(srv.URL), t.TempDir(), discard())

	for file, want := range map[int]bool{1: true, 2: false, 3: false, -1: true} {
		if got := c.WholeFile(t.Context(), otherHash, file); got != want {
			t.Errorf("file %d whole = %v, want %v", file, got, want)
		}
	}
}
