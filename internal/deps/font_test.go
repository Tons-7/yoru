package deps

import (
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"sync"
	"sync/atomic"
	"testing"
)

func TestTheJapaneseFontIsFetchedOnceAndChecked(t *testing.T) {
	body := []byte("a font")
	sum := sha256.Sum256(body)
	var asked atomic.Int32
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		asked.Add(1)
		w.Write(body)
	}))
	defer srv.Close()
	m := New(t.TempDir(), slog.New(slog.NewTextHandler(io.Discard, nil)))

	if path, err := m.font(t.Context(), "f.otf", srv.URL, hex.EncodeToString(make([]byte, 32))); !errors.Is(err, errChecksum) {
		t.Fatalf("path %q, err %v; want a changed file refused", path, err)
	}
	if _, err := os.Stat(filepath.Join(m.binDir, "fonts", "f.otf")); err == nil {
		t.Fatal("a file with the wrong checksum was kept")
	}

	asked.Store(0)
	var all sync.WaitGroup
	for range 5 {
		all.Go(func() {
			path, err := m.font(t.Context(), "f.otf", srv.URL, hex.EncodeToString(sum[:]))
			got, _ := os.ReadFile(path)
			if err != nil || string(got) != string(body) {
				t.Errorf("read %q, err %v", got, err)
			}
		})
	}
	all.Wait()
	if n := asked.Load(); n != 1 {
		t.Fatalf("fetched %d times, want once", n)
	}
	left, _ := filepath.Glob(filepath.Join(m.binDir, ".install-*"))
	if len(left) != 0 {
		t.Fatalf("left %v behind", left)
	}
}
