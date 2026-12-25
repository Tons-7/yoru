package library

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"slices"
	"sync"
	"testing"

	"yoru/internal/store"
	"yoru/internal/torrent"
)

type deletingEngine struct {
	mu       sync.Mutex
	folder   string
	included []bool
	refuse   int
	files    []string
	whole    int
}

func (e *deletingEngine) handler() http.Handler {
	mux := http.NewServeMux()
	mux.HandleFunc("GET /torrents", func(w http.ResponseWriter, r *http.Request) {
		json.NewEncoder(w).Encode(map[string]any{"torrents": []map[string]any{{"id": 5, "info_hash": "pack", "name": "Pack"}}})
	})
	mux.HandleFunc("GET /torrents/{id}", func(w http.ResponseWriter, r *http.Request) {
		e.mu.Lock()
		defer e.mu.Unlock()
		if e.refuse != 0 {
			e.refuse--
			http.Error(w, "busy", http.StatusInternalServerError)
			return
		}
		var files []map[string]any
		for i, on := range e.included {
			name := string(rune('a'+i)) + ".mkv"
			files = append(files, map[string]any{"name": name, "components": []string{name}, "length": 1 << 30, "included": on})
		}
		json.NewEncoder(w).Encode(map[string]any{"info_hash": "pack", "name": "Pack", "output_folder": e.folder, "files": files})
	})
	mux.HandleFunc("POST /torrents/{id}/files/{file}/delete", func(w http.ResponseWriter, r *http.Request) {
		e.mu.Lock()
		e.files = append(e.files, r.PathValue("file"))
		e.mu.Unlock()
		w.Write([]byte(`{}`))
	})
	mux.HandleFunc("POST /torrents/{id}/delete", func(w http.ResponseWriter, r *http.Request) {
		e.mu.Lock()
		e.whole++
		e.mu.Unlock()
		w.Write([]byte(`{}`))
	})
	return mux
}

func TestAPackIsNotDeletedWithAFileYoruHasNoRecordOf(t *testing.T) {
	const always = -1
	auto := func(c *Cache) (int, error) { return c.AutoDelete(context.Background(), 7) }
	byHand := func(c *Cache) (int, error) {
		_, err := c.RemoveFile(context.Background(), "pack", 0)
		return 1, err
	}
	for _, tc := range []struct {
		name     string
		remove   func(*Cache) (int, error)
		included []bool
		refuse   int
		outside  bool
		removed  int
		files    []string
		whole    int
	}{
		{name: "auto-delete, another file is in the pack", remove: auto, included: []bool{true, true}, removed: 1, files: []string{"0"}},
		{name: "auto-delete, the other file was left out", remove: auto, included: []bool{true, false}, removed: 1, whole: 1},
		{name: "auto-delete, the files can't be read at first", remove: auto, included: []bool{true, true}, refuse: 1, removed: 1, files: []string{"0"}},
		{name: "auto-delete, the files can't be read", remove: auto, included: []bool{true, true}, refuse: always},
		{name: "auto-delete, the pack is in another folder", remove: auto, included: []bool{true, true}, outside: true},
		{name: "by hand, another file is in the pack", remove: byHand, included: []bool{true, true}, removed: 1, files: []string{"0"}},
		{name: "by hand, the other file was left out", remove: byHand, included: []bool{true, false}, removed: 1, whole: 1},
		{name: "by hand, the files can't be read", remove: byHand, included: []bool{true, true}, refuse: always, removed: 1, files: []string{"0"}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			ctx := context.Background()
			engine := &deletingEngine{included: tc.included, refuse: tc.refuse}
			srv := httptest.NewServer(engine.handler())
			t.Cleanup(srv.Close)
			st := prefetchStore(t)
			c := NewCache(st, torrent.NewClient(srv.URL), t.TempDir(), discard())
			engine.folder = c.dir
			if tc.outside {
				engine.folder = t.TempDir()
			}
			if err := st.SetSetting(ctx, "cache.autodelete", "now"); err != nil {
				t.Fatal(err)
			}
			packEpisode(t, c, st, 0, 1)
			if _, err := st.MarkWatched(ctx, 7, 1); err != nil {
				t.Fatal(err)
			}

			n, err := tc.remove(c)
			if err != nil || n != tc.removed {
				t.Errorf("removed %d (err %v), want %d", n, err, tc.removed)
			}
			if !slices.Equal(engine.files, tc.files) || engine.whole != tc.whole {
				t.Errorf("deleted files %v and the whole pack %d times; want files %v and the pack %d times",
					engine.files, engine.whole, tc.files, tc.whole)
			}
			left, err := st.DownloadFiles(ctx, "pack")
			if err != nil {
				t.Fatal(err)
			}
			if gone := len(left) == 0; gone != (tc.removed > 0) {
				t.Errorf("still on record: %+v", left)
			}
		})
	}
}

func writeVideo(t *testing.T, c *Cache, parts ...string) string {
	t.Helper()
	path := filepath.Join(append([]string{c.dir}, parts...)...)
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte("video"), 0o644); err != nil {
		t.Fatal(err)
	}
	return path
}

func TestADownloadThatIsGoneSparesAnotherOfTheSameName(t *testing.T) {
	const name = "Show - 01.mkv"
	const first, second = "aaaaaaaa11", "bbbbbbbb22"
	ctx := context.Background()

	t.Run("on record", func(t *testing.T) {
		c, st, _ := ownedFixture(t)
		record(t, st, first, name, 0)
		record(t, st, second, name, 0)
		path := writeVideo(t, c, name)

		if err := c.evict(ctx, store.CacheEntry{InfoHash: first}); err != nil {
			t.Fatal(err)
		}
		if left := hashes(t, st); left[first] || !left[second] {
			t.Fatalf("on record: %v, want only the second download", left)
		}
		if !fileExists(path) {
			t.Fatal("removing one download deleted the file of another with the same name")
		}

		if err := c.evict(ctx, store.CacheEntry{InfoHash: second}); err != nil {
			t.Fatal(err)
		}
		if fileExists(path) {
			t.Error("the file stayed with no download left that uses its name")
		}
	})

	t.Run("a file in the engine", func(t *testing.T) {
		c, st, engine := ownedFixture(t)
		record(t, st, first, name, 0)
		engine.ids[1] = name
		path := writeVideo(t, c, name)

		if err := c.evict(ctx, store.CacheEntry{InfoHash: first}); err != nil {
			t.Fatal(err)
		}
		if !fileExists(path) || engine.wasDeleted(name) {
			t.Error("deleted the file of a download the engine still holds")
		}
	})

	t.Run("a folder in the engine", func(t *testing.T) {
		c, st, engine := ownedFixture(t)
		record(t, st, first, "Pack", 0)
		engine.ids[1] = "other"
		path := writeVideo(t, c, "Pack", name)
		engine.folder = filepath.Dir(path)

		if err := c.evict(ctx, store.CacheEntry{InfoHash: first}); err != nil {
			t.Fatal(err)
		}
		if !fileExists(path) {
			t.Error("deleted the folder of a download the engine still holds")
		}
	})
}
