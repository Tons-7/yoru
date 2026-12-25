package server

import (
	"fmt"
	"io"
	"io/fs"
	"log/slog"
	"net/http"
	"path/filepath"
	"runtime"
	"strings"
	"syscall"
	"testing"

	"yoru/internal/config"
	"yoru/internal/library"
)

func TestANearlyFullDriveWarnsAndRemovesNothing(t *testing.T) {
	was := cacheSpace
	t.Cleanup(func() { cacheSpace = was })
	h, held := watchedShowHarness(t)
	for _, ep := range []int{1, 2} {
		if _, err := h.store.MarkWatched(t.Context(), 1, ep); err != nil {
			t.Fatal(err)
		}
	}
	free, total := int64(library.MinFree), int64(100<<30)
	cacheSpace = func(string) (int64, int64, string, error) { return free, total, "D:", nil }
	if _, body := h.call(t, "GET", "/api/cache/full?id=1", ""); body["full"] != false || body["freeBytes"] != nil {
		t.Fatalf("with room left it answers %v", body)
	}

	free = 1 << 30
	_, body := h.call(t, "GET", "/api/cache/full?id=1", "")
	if body["full"] != false || body["freeBytes"] != float64(free) || body["drive"] != "D:" || body["watched"] != float64(2) {
		t.Fatalf("on a nearly full drive it answers %v", body)
	}
	if left := held(); len(left) != 3 {
		t.Errorf("left = %v, a warning removes nothing", left)
	}

	total = 0
	if _, body := h.call(t, "GET", "/api/cache/full?id=1", ""); body["freeBytes"] != nil {
		t.Errorf("a drive that doesn't tell its size warns: %v", body)
	}
}

func TestASmallerBudgetSaysWhatWouldGo(t *testing.T) {
	h, held := watchedShowHarness(t)
	for ep := 1; ep <= 3; ep++ {
		if err := h.store.SetCacheBytes(t.Context(), fmt.Sprintf("ep%d", ep), 0, 1<<30, true); err != nil {
			t.Fatal(err)
		}
	}
	for _, ep := range []int{1, 2} {
		if _, err := h.store.MarkWatched(t.Context(), 1, ep); err != nil {
			t.Fatal(err)
		}
	}
	code, body := h.call(t, "GET", "/api/cache/over?budget=1073741824", "")
	if code != http.StatusOK || body["episodes"] != float64(2) || body["bytes"] != float64(2<<30) {
		t.Fatalf("answered %d: %v, want the 2 watched episodes", code, body)
	}
	if _, body := h.call(t, "GET", "/api/cache/over?budget=5368709120", ""); body["episodes"] != float64(0) {
		t.Errorf("a budget with room would take %v", body["episodes"])
	}
	if code, _ := h.call(t, "GET", "/api/cache/over?budget=ten", ""); code != http.StatusBadRequest {
		t.Errorf("a budget that isn't a number answered %d", code)
	}
	if left := held(); len(left) != 3 {
		t.Errorf("left = %v, asking removes nothing", left)
	}
}

func TestSavingOnAFullDriveNamesTheDrive(t *testing.T) {
	data := t.TempDir()
	h := newHarness(t, config.Config{}.WithDataDir(data), nil)
	var pages int
	if err := h.db.W.QueryRow(`PRAGMA page_count`).Scan(&pages); err != nil {
		t.Fatal(err)
	}
	if _, err := h.db.W.Exec(fmt.Sprintf(`PRAGMA max_page_count = %d`, pages)); err != nil {
		t.Fatal(err)
	}
	want := "The drive with Yoru's data is full"
	if drive := filepath.VolumeName(data); drive != "" {
		want = "Drive " + drive + " on the PC is full"
	}
	var code int
	var body map[string]any
	for _, key := range []string{"release.avoid_groups", "release.prefer_groups", "release.exclude_terms"} {
		if code, body = h.call(t, "POST", "/api/prefs", fmt.Sprintf(`{"key":%q,"value":%q}`, key, strings.Repeat("x", 4000))); code != http.StatusOK {
			break
		}
	}
	said, _ := body["error"].(string)
	if code != http.StatusInsufficientStorage || body["fullDrive"] != want || !strings.HasPrefix(said, want) {
		t.Fatalf("answered %d: %v, want %q", code, body, want)
	}
}

func TestAFileThatDoesNotFitNamesItsOwnDrive(t *testing.T) {
	episodes := t.TempDir()
	h := newHarness(t, config.Config{CacheDir: episodes}.WithDataDir(t.TempDir()), nil)
	full := syscall.Errno(28)
	if runtime.GOOS == "windows" {
		full = 112
	}
	for path, drive := range map[string]string{
		filepath.Join(episodes, "a.mkv"):              "the episodes",
		filepath.Join(h.server.cfg.DataDir(), "a.db"): "Yoru's data",
	} {
		want := "The drive with " + drive + " is full"
		if v := filepath.VolumeName(path); v != "" {
			want = "Drive " + v + " on the PC is full"
		}
		if got := h.server.fullDrive(&fs.PathError{Op: "write", Path: path, Err: full}); got != want {
			t.Errorf("%s: %q, want %q", path, got, want)
		}
	}
}

func TestAnOrdinaryFailureIsNotAFullDrive(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	h.server.log = slog.New(slog.NewTextHandler(io.Discard, nil))
	for _, err := range []error{fs.ErrPermission, &fs.PathError{Op: "open", Path: "x", Err: fs.ErrNotExist}} {
		if words := h.server.fullDrive(err); words != "" {
			t.Errorf("%v says %q", err, words)
		}
	}
}
