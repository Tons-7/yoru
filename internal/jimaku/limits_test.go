package jimaku

import (
	"errors"
	"io"
	"net/http"
	"net/http/httptest"
	"slices"
	"strings"
	"testing"
)

func TestWhichFilesAreSubtitles(t *testing.T) {
	var srv *httptest.Server
	srv = httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch r.URL.Path {
		case "/api/entries/search":
			io.WriteString(w, `[{"id":1},{"id":2}]`)
		case "/api/entries/1/files":
			io.WriteString(w, `[{"name":"a.ASS","url":"u"},{"name":"b.Srt","url":"u"},{"name":"c.ssa","url":"u"},{"name":"d.vtt","url":"u"},
				{"name":"e.7z","url":"u"},{"name":"f.rar","url":"u"},{"name":"g.ass.zip","url":"u"},{"name":"ass","url":"u"},{"name":"h.sup","url":"u"}]`)
		default:
			w.WriteHeader(http.StatusInternalServerError)
		}
	}))
	defer srv.Close()
	files, err := NewAt(srv.URL, srv.Client()).Files(t.Context(), "k", 5, 1)
	if err != nil {
		t.Fatalf("one entry failing lost the other's files: %v", err)
	}
	var names []string
	for _, f := range files {
		names = append(names, f.Name)
	}
	if !slices.Equal(names, []string{"a.ASS", "b.Srt", "c.ssa", "d.vtt"}) {
		t.Errorf("files %v", names)
	}
}

func TestJimakuSaysWhatWentWrong(t *testing.T) {
	status := http.StatusTooManyRequests
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) { w.WriteHeader(status) }))
	defer srv.Close()
	c := NewAt(srv.URL, srv.Client())
	for code, want := range map[int]error{http.StatusTooManyRequests: ErrBusy, http.StatusUnauthorized: ErrKey, http.StatusForbidden: ErrKey} {
		status = code
		if err := c.Check(t.Context(), "k"); !errors.Is(err, want) {
			t.Errorf("%d: %v, want %v", code, err, want)
		}
	}
	status = http.StatusBadGateway
	if err := c.Check(t.Context(), "k"); err == nil || !strings.Contains(Cause(err).Error(), "502") {
		t.Errorf("502: %v", err)
	}
	if _, err := c.Files(t.Context(), "k", 5, 1); err == nil {
		t.Error("a failing search gave files")
	}
	if _, err := NewAt("http://127.0.0.1:1", http.DefaultClient).Fetch(t.Context(), "k", "http://127.0.0.1:1/x.ass"); err == nil || !strings.Contains(err.Error(), "Jimaku") {
		t.Errorf("unreachable: %v", err)
	}
}

func TestABlockPageIsNotAWrongKey(t *testing.T) {
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		w.Header().Set("Content-Type", "text/html; charset=utf-8")
		w.WriteHeader(http.StatusForbidden)
		io.WriteString(w, "<html>Access denied</html>")
	}))
	defer srv.Close()
	if err := NewAt(srv.URL, srv.Client()).Check(t.Context(), "k"); !errors.Is(err, ErrBlocked) {
		t.Errorf("a block page: %v, want ErrBlocked", err)
	}
}

func TestAnOversizedAnswerIsRefused(t *testing.T) {
	size := 0
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) { w.Write(make([]byte, size)) }))
	defer srv.Close()
	c := NewAt(srv.URL, srv.Client())
	size = 16 << 20
	if body, err := c.Fetch(t.Context(), "k", srv.URL+"/x.ass"); err != nil || len(body) != size {
		t.Errorf("a file at the limit: %d bytes, %v", len(body), err)
	}
	size++
	if _, err := c.Fetch(t.Context(), "k", srv.URL+"/x.ass"); err == nil || !strings.Contains(err.Error(), "16 MB") {
		t.Errorf("a file past the limit: %v", err)
	}
	size = 4<<20 + 1
	if err := c.Check(t.Context(), "k"); err == nil || !strings.Contains(err.Error(), "4 MB") {
		t.Errorf("a list past the limit: %v", err)
	}
}
