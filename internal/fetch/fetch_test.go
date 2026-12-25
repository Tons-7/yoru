package fetch

import (
	"bytes"
	"errors"
	"io"
	"net/http"
	"net/http/httptest"
	"sync/atomic"
	"testing"
	"time"
)

func TestADroppedDownloadCarriesOn(t *testing.T) {
	was := resumeWait
	resumeWait = time.Millisecond
	t.Cleanup(func() { resumeWait = was })
	whole := bytes.Repeat([]byte("0123456789"), 5000)
	for name, c := range map[string]struct {
		silent, changed, plain bool
		want                   error
	}{
		"dropped":                  {},
		"silent":                   {silent: true},
		"replaced by another file": {changed: true, want: io.ErrUnexpectedEOF},
		"no way to tell":           {plain: true, want: io.ErrUnexpectedEOF},
	} {
		var asked atomic.Int32
		srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			n := asked.Add(1)
			if !c.plain {
				w.Header().Set("ETag", `"one"`)
			}
			if c.changed && n > 1 {
				w.Header().Set("ETag", `"two"`)
			}
			if n == 2 && !c.changed {
				w.WriteHeader(http.StatusBadGateway)
				return
			}
			if n > 1 {
				http.ServeContent(w, r, "", time.Time{}, bytes.NewReader(whole))
				return
			}
			w.Header().Set("Content-Length", "50000")
			w.Write(whole[:20000])
			w.(http.Flusher).Flush()
			if c.silent {
				<-r.Context().Done()
			}
			panic(http.ErrAbortHandler)
		}))
		body, err := Open(t.Context(), http.DefaultClient, srv.URL, "test", 300*time.Millisecond)
		if err != nil {
			t.Fatal(name, err)
		}
		got, err := io.ReadAll(body)
		body.Close()
		if !errors.Is(err, c.want) || c.want == nil && !bytes.Equal(got, whole) {
			t.Errorf("%s: %d of %d bytes, %v; want %v", name, len(got), len(whole), err, c.want)
		}
		srv.CloseClientConnections()
		srv.Close()
	}
}

func TestAServerThatNeverAnswersIsGivenUp(t *testing.T) {
	stop := make(chan struct{})
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		select {
		case <-r.Context().Done():
		case <-stop:
		}
	}))
	defer srv.Close()
	defer close(stop)
	if _, err := Open(t.Context(), http.DefaultClient, srv.URL, "test", 50*time.Millisecond); !errors.Is(err, ErrStalled) {
		t.Errorf("%v", err)
	}
	refused := httptest.NewServer(http.NotFoundHandler())
	defer refused.Close()
	var status Status
	if _, err := Open(t.Context(), http.DefaultClient, refused.URL, "test", time.Second); !errors.As(err, &status) || status.Code != http.StatusNotFound {
		t.Errorf("%v", err)
	}
}
