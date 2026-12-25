package server

import (
	"context"
	"encoding/json"
	"io"
	"log/slog"
	"net/http"
	"os"
	"path/filepath"
	"testing"
	"time"

	"yoru/internal/config"
	"yoru/internal/library"
	"yoru/internal/store"
)

func waitFor(t *testing.T, what string, done func() bool) {
	t.Helper()
	for end := time.Now().Add(10 * time.Second); !done(); time.Sleep(20 * time.Millisecond) {
		if time.Now().After(end) {
			t.Fatal("timed out waiting for " + what)
		}
	}
}

func TestFoldersAddedBeforeTheTitleListAreMatchedOnceItArrives(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	ctx := context.Background()
	h.server.scanner = library.NewScanner(h.store, slog.New(slog.NewTextHandler(io.Discard, nil)))
	if err := h.server.RebuildIndex(ctx); err != nil {
		t.Fatal(err)
	}
	dir := t.TempDir()
	f, err := os.Create(filepath.Join(dir, "[SubsPlease] Sousou no Frieren - 10 (1080p).mkv"))
	if err != nil {
		t.Fatal(err)
	}
	if err := f.Truncate(21 << 20); err != nil {
		t.Fatal(err)
	}
	f.Close()
	paths, _ := json.Marshal([]string{dir})
	if err := h.store.SetSetting(ctx, "library.paths", string(paths)); err != nil {
		t.Fatal(err)
	}
	if err := h.server.ScanLibrary(ctx); err != nil {
		t.Fatal(err)
	}
	if _, body := h.call(t, "GET", "/api/local", ""); body["titlesPending"] != true {
		t.Errorf("body = %v, want it to say the title list is not here yet", body)
	}

	if _, err := h.store.SaveCorpus(ctx, []store.CorpusEntry{{AniListID: 154587, Kind: "TV", Episodes: 28,
		Titles: []store.CorpusTitle{{Text: "Sousou no Frieren", Kind: "primary"}}}}); err != nil {
		t.Fatal(err)
	}
	if err := h.server.RebuildIndex(ctx); err != nil {
		t.Fatal(err)
	}
	waitFor(t, "the file to be matched", func() bool {
		f, _ := h.store.LocalEpisode(ctx, 154587, 10)
		return f.ID != 0 && !h.server.scanning.Load()
	})
	if _, body := h.call(t, "GET", "/api/local", ""); body["titlesPending"] != false {
		t.Errorf("body = %v, want the title list ready", body)
	}
}

func TestTheTitleIndexIsHeldOnlyWhileThereAreFolders(t *testing.T) {
	h, _, _, dir := localHarness(t)
	ctx := context.Background()
	if _, err := h.store.SaveCorpus(ctx, []store.CorpusEntry{{AniListID: 1, Kind: "TV", Episodes: 12,
		Titles: []store.CorpusTitle{{Text: "Show", Kind: "primary"}}}}); err != nil {
		t.Fatal(err)
	}
	held := func() int {
		if ix := h.server.index.get(); ix != nil {
			return ix.Len()
		}
		return 0
	}
	if err := h.server.RebuildIndex(ctx); err != nil || held() != 0 {
		t.Fatalf("no folders: %v, %d shows held in memory", err, held())
	}
	if _, body := h.call(t, "GET", "/api/local", ""); body["titlesPending"] != false {
		t.Errorf("no folders, and it still says the title list is awaited: %v", body)
	}

	add, _ := json.Marshal(map[string]any{"paths": []string{dir}})
	if code, body := h.call(t, "POST", "/api/local/paths", string(add)); code != http.StatusOK {
		t.Fatalf("adding a folder answered %d %v", code, body)
	}
	waitFor(t, "the index to be built for the new folder", func() bool { return held() == 1 && !h.server.scanning.Load() })
	if code, body := h.call(t, "POST", "/api/local/paths", `{"paths":[]}`); code != http.StatusOK {
		t.Fatalf("removing the folder answered %d %v", code, body)
	}
	waitFor(t, "the index to be let go", func() bool { return h.server.index.get() == nil && !h.server.scanning.Load() })

	if err := h.store.SetSetting(ctx, "library.paths", string(must(json.Marshal([]string{dir})))); err != nil {
		t.Fatal(err)
	}
	if code, body := h.call(t, "POST", "/api/local/scan", ""); code != http.StatusAccepted {
		t.Fatalf("a scan asked for before the index is built answered %d %v", code, body)
	}
	waitFor(t, "the scan to build the index", func() bool { return held() == 1 && !h.server.scanning.Load() })
}

func must[T any](v T, err error) T {
	if err != nil {
		panic(err)
	}
	return v
}

func TestRemovingTheLastFolderMidScanRetiresItsFiles(t *testing.T) {
	h, _, _, _ := localHarness(t)
	ctx := context.Background()
	if err := h.server.RebuildIndex(ctx); err != nil {
		t.Fatal(err)
	}
	h.server.scanning.Store(true)
	if code, body := h.call(t, "POST", "/api/local/paths", `{"paths":[]}`); code != http.StatusOK {
		t.Fatalf("removing the folder answered %d %v", code, body)
	}
	waitFor(t, "another scan to be asked for", h.server.rescan.Load)
	h.server.scanning.Store(false)
}

func TestFilesOfAFolderTakenOutAreNoLongerOffered(t *testing.T) {
	for name, folders := range map[string]func(string) []string{
		"kept":                  func(dir string) []string { return []string{dir} },
		"the last one removed":  func(string) []string { return []string{} },
		"swapped for a new one": func(string) []string { return []string{t.TempDir()} },
	} {
		h, _, _, dir := localHarness(t)
		h.server.scanner = nil
		body := string(must(json.Marshal(map[string]any{"paths": folders(dir)})))
		if code, out := h.call(t, "POST", "/api/local/paths", body); code != http.StatusOK {
			t.Fatalf("%s: answered %d %v", name, code, out)
		}
		if f, err := h.store.LocalEpisode(t.Context(), 1, 1); err != nil || (f.ID != 0) != (name == "kept") {
			t.Errorf("%s: episode 1 on this computer is %+v (%v)", name, f, err)
		}
	}
}

func TestLocalFoldersThatCannotBeReadAreNotReportedAsNone(t *testing.T) {
	h, _, _, _ := localHarness(t)
	if err := h.store.SetSetting(context.Background(), "library.paths", `{broken`); err != nil {
		t.Fatal(err)
	}
	if code, body := h.call(t, "GET", "/api/local", ""); code != http.StatusBadGateway || body["error"] == nil {
		t.Fatalf("answered %d %v, want a failure the page can retry", code, body)
	}
}

func TestAShowOnDiskOpensWhileAniListIsDown(t *testing.T) {
	h := newHarness(t, config.Config{}, func(w http.ResponseWriter, _ *http.Request) {
		io.WriteString(w, `{"errors":[{"message":"Internal Server Error","status":500}]}`)
	})
	ctx := context.Background()
	if _, err := h.store.SaveCorpus(ctx, []store.CorpusEntry{
		{AniListID: 7, MalID: 70, Kind: "TV", Episodes: 12, Titles: []store.CorpusTitle{{Text: "On Disk", Kind: "primary"}}},
		{AniListID: 8, Kind: "TV", Episodes: 12, Titles: []store.CorpusTitle{{Text: "Elsewhere", Kind: "primary"}}},
	}); err != nil {
		t.Fatal(err)
	}
	if _, err := h.store.SaveLocalFiles(ctx, 1, []store.LocalFile{{Path: "a.mkv", Size: 1, AnimeID: 7, Episode: 1}}); err != nil {
		t.Fatal(err)
	}
	code, body := h.call(t, "GET", "/api/anime/7", "")
	if code != http.StatusOK || body["title"] != "On Disk" || body["episodes"] != float64(12) || body["malId"] != float64(70) || body["partial"] != true {
		t.Errorf("a show on disk answered %d %v, want what the title list knows", code, body)
	}
	if code, _ := h.call(t, "GET", "/api/anime/8", ""); code != http.StatusBadGateway {
		t.Errorf("a show with no files answered %d, want the retry message", code)
	}
}
