package server

import (
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"yoru/internal/deps"
)

func TestTheJapaneseFontIsServedToKeep(t *testing.T) {
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	bin := t.TempDir()
	kept := filepath.Join(bin, "fonts", "NotoSansJP-Regular.otf")
	if err := os.MkdirAll(filepath.Dir(kept), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(kept, []byte("a font"), 0o644); err != nil {
		t.Fatal(err)
	}
	ask := func(s *Server) *httptest.ResponseRecorder {
		w := httptest.NewRecorder()
		s.japaneseFont(w, httptest.NewRequest(http.MethodGet, "/api/fonts/japanese", nil))
		return w
	}
	got := ask(&Server{log: log, deps: deps.New(bin, log)})
	if got.Code != http.StatusOK || got.Body.String() != "a font" || !strings.Contains(got.Header().Get("Cache-Control"), "immutable") {
		t.Fatalf("%d %q %v", got.Code, got.Body, got.Header())
	}
	if got := ask(&Server{log: log}); got.Code != http.StatusNotFound {
		t.Fatalf("%d without a download manager, want 404", got.Code)
	}
}
