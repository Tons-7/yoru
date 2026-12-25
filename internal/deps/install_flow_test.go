package deps

import (
	"context"
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"testing"
	"time"
)

func TestTheHookRunsBeforeAnInstallIsDone(t *testing.T) {
	const name = "test-tool"
	srv, digest := serveBytes(t, []byte("tool"))
	was := components
	components = append(slices.Clone(components), component{name: name, files: []string{"tool"},
		resolve: func(context.Context, *Manager) (Release, error) {
			return Release{Version: "1", URL: srv.URL + "/tool", Digest: digest}, nil
		}})
	t.Cleanup(func() { components = was })
	stage := func(m *Manager) Stage {
		for _, p := range m.Status() {
			if p.Component == name {
				return p.Stage
			}
		}
		return ""
	}

	m := New(t.TempDir(), slog.New(slog.NewTextHandler(io.Discard, nil)))
	seen := make(chan Stage, 1)
	m.OnInstalled(func(string) { seen <- stage(m) })
	if err := m.Install(name); err != nil {
		t.Fatal(err)
	}
	select {
	case at := <-seen:
		if at == StageDone {
			t.Error("the install was called done before the encoder was looked for again")
		}
	case <-time.After(20 * time.Second):
		t.Fatalf("the hook never ran; the install is at %+v", m.Status())
	}
	for range 200 {
		if stage(m) == StageDone {
			return
		}
		time.Sleep(10 * time.Millisecond)
	}
	t.Errorf("the install ended as %+v", m.Status())
}

func TestADroppedToolDownloadCarriesOn(t *testing.T) {
	body := strings.Repeat("0123456789", 20_000)
	var asked []string
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		asked = append(asked, r.Header.Get("Range"))
		w.Header().Set("ETag", `"one"`)
		if r.Header.Get("Range") != "" {
			http.ServeContent(w, r, "tool", time.Time{}, strings.NewReader(body))
			return
		}
		w.Header().Set("Content-Length", strconv.Itoa(len(body)))
		io.WriteString(w, body[:len(body)/2])
	}))
	t.Cleanup(srv.Close)

	m := New(t.TempDir(), slog.New(slog.NewTextHandler(io.Discard, nil)))
	dest := filepath.Join(t.TempDir(), "file")
	if err := m.download(context.Background(), "ffmpeg", srv.URL, dest, ""); err != nil {
		t.Fatal(err)
	}
	if got, _ := os.ReadFile(dest); string(got) != body {
		t.Errorf("%d bytes arrived, want %d", len(got), len(body))
	}
	if len(asked) != 2 || asked[1] != fmt.Sprintf("bytes=%d-", len(body)/2) {
		t.Errorf("asked for %q, want the missing half", asked)
	}
}

func TestALimitedNetworkIsNamed(t *testing.T) {
	for name, c := range map[string]struct {
		status int
		header map[string]string
		want   string
	}{
		"used up": {http.StatusForbidden, map[string]string{"X-RateLimit-Remaining": "0",
			"X-RateLimit-Reset": strconv.FormatInt(time.Now().Add(12*time.Minute).Unix(), 10)}, "GitHub is limiting downloads from this network. Try again in about 12 min."},
		"asked to wait": {http.StatusTooManyRequests, map[string]string{"Retry-After": "60"}, "GitHub is limiting downloads from this network. Try again in about 1 min."},
		"refused":       {http.StatusForbidden, map[string]string{"X-RateLimit-Remaining": "40"}, "HTTP 403 from "},
	} {
		srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			for k, v := range c.header {
				w.Header().Set(k, v)
			}
			w.WriteHeader(c.status)
		}))
		m := New(t.TempDir(), slog.New(slog.NewTextHandler(io.Discard, nil)))
		err := m.getJSON(context.Background(), srv.URL+"/repos/some/thing/releases/latest", &struct{}{})
		srv.Close()
		if err == nil || !strings.HasPrefix(err.Error(), c.want) {
			t.Errorf("%s: %v, want %q", name, err, c.want)
		}
	}
}
