package server

import (
	"bytes"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"testing/iotest"
	"time"

	"yoru/internal/config"
	"yoru/internal/db"
	"yoru/internal/store"
)

func restoreHarness(t *testing.T) (*harness, string, chan struct{}) {
	t.Helper()
	dir := t.TempDir()
	relaunched := make(chan struct{}, 1)
	h := newHarness(t, config.Config{}.WithDataDir(dir), nil, func(d *Deps) {
		d.Relaunch = func() { relaunched <- struct{}{} }
	})
	return h, dir, relaunched
}

func (h *harness) restore(body io.Reader) *httptest.ResponseRecorder {
	req := httptest.NewRequest(http.MethodPost, "/api/backup/full", body)
	req.RemoteAddr = "127.0.0.1:1"
	req.Host = "127.0.0.1:4321"
	rec := httptest.NewRecorder()
	h.handler.ServeHTTP(rec, req)
	return rec
}

func TestARefusedRestoreSaysWhatWentWrong(t *testing.T) {
	f, err := os.CreateTemp(t.TempDir(), "x")
	if err != nil {
		t.Fatal(err)
	}
	f.Close()
	_, drive := io.Copy(f, strings.NewReader("data"))
	_, large := io.Copy(io.Discard, http.MaxBytesReader(nil, io.NopCloser(strings.NewReader("data")), 2))
	for _, c := range []struct {
		err  error
		code int
	}{{drive, http.StatusInsufficientStorage}, {large, http.StatusRequestEntityTooLarge}, {io.ErrUnexpectedEOF, http.StatusBadRequest}} {
		if code, why := restoreRefusal(c.err); c.err == nil || code != c.code || why == "" {
			t.Errorf("%v answered %d %q, want %d", c.err, code, why, c.code)
		}
	}
}

func leftovers(t *testing.T, dir string) []string {
	t.Helper()
	var found []string
	for _, pattern := range []string{".restore-*", ".backup-*"} {
		names, err := filepath.Glob(filepath.Join(dir, pattern))
		if err != nil {
			t.Fatal(err)
		}
		found = append(found, names...)
	}
	return found
}

func TestAFullBackupComesBackWhole(t *testing.T) {
	h, dir, relaunched := restoreHarness(t)
	h.store.SetSetting(t.Context(), "marker", "history")
	if code, body := h.call(t, "PUT", "/api/own-subtitle/5/2", `{"name":"mine.ass","ass":"kept words"}`); code != http.StatusNoContent {
		t.Fatalf("keep a subtitle: %d %v", code, body)
	}

	code, _, backup := h.fetch(t, "GET", "/api/backup/full")
	if code != http.StatusOK || len(backup) == 0 {
		t.Fatalf("backup: %d, %d bytes", code, len(backup))
	}
	if rec := h.restore(bytes.NewReader(backup)); rec.Code != http.StatusOK || !strings.Contains(rec.Body.String(), `"restart":true`) {
		t.Fatalf("restore: %d %s", rec.Code, rec.Body.String())
	}
	waiting := db.RestorePath(filepath.Join(dir, "yoru.db"))
	if err := db.CheckBackup(waiting); err != nil {
		t.Fatalf("the waiting file: %v", err)
	}
	if left := leftovers(t, dir); len(left) != 0 {
		t.Errorf("left behind: %v", left)
	}
	select {
	case <-relaunched:
	case <-time.After(10 * time.Second):
		t.Error("Yoru did not restart")
	}

	elsewhere := t.TempDir()
	if err := os.Rename(waiting, db.RestorePath(filepath.Join(elsewhere, "yoru.db"))); err != nil {
		t.Fatal(err)
	}
	if restored, err := db.ApplyPendingRestore(filepath.Join(elsewhere, "yoru.db")); err != nil || !restored {
		t.Fatalf("restore at the next start: %v, %v", restored, err)
	}
	conn, err := db.Open(filepath.Join(elsewhere, "yoru.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	if err := conn.UnpackSubtitles(filepath.Join(elsewhere, "subtitles")); err != nil {
		t.Fatal(err)
	}
	if got, _ := store.New(conn).Setting(t.Context(), "marker"); got != "history" {
		t.Errorf("marker = %q", got)
	}
	if got, err := os.ReadFile(filepath.Join(elsewhere, "subtitles", "5-2.json")); err != nil || !strings.Contains(string(got), "kept words") {
		t.Errorf("the kept subtitle: %q, %v", got, err)
	}
}

func TestABadRestoreLeavesTheWaitingOneAlone(t *testing.T) {
	h, dir, relaunched := restoreHarness(t)
	_, _, backup := h.fetch(t, "GET", "/api/backup/full")
	waiting := db.RestorePath(filepath.Join(dir, "yoru.db"))
	if err := os.WriteFile(waiting, []byte("chosen before"), 0o600); err != nil {
		t.Fatal(err)
	}
	half := backup[:len(backup)/2]
	for name, body := range map[string]io.Reader{
		"junk":            strings.NewReader("holiday photos"),
		"half a file":     bytes.NewReader(half),
		"a lost upload":   io.MultiReader(bytes.NewReader(half), iotest.ErrReader(io.ErrUnexpectedEOF)),
		"nothing at all":  strings.NewReader(""),
		"a whole but cut": io.MultiReader(bytes.NewReader(backup), iotest.ErrReader(io.ErrUnexpectedEOF)),
	} {
		if rec := h.restore(body); rec.Code != http.StatusBadRequest {
			t.Errorf("%s: %d %s", name, rec.Code, rec.Body.String())
		}
		if got, _ := os.ReadFile(waiting); string(got) != "chosen before" {
			t.Errorf("%s replaced the waiting backup", name)
		}
		if left := leftovers(t, dir); len(left) != 0 {
			t.Errorf("%s left behind: %v", name, left)
		}
	}
	if len(relaunched) != 0 {
		t.Error("a refused backup restarted Yoru")
	}
}
