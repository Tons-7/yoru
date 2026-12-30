package server

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"yoru/internal/config"
	"yoru/internal/library"
	"yoru/internal/netlist"
	"yoru/internal/store"
	"yoru/internal/torrent"
)

type awayEngine struct{ network torrent.Network }

func (e *awayEngine) Ensure(context.Context) error {
	return fmt.Errorf("%w: waiting for its network", torrent.ErrUnavailable)
}
func (e *awayEngine) Network() torrent.Network { return e.network }

func engineAway(t *testing.T, h *harness, network torrent.Network) {
	t.Helper()
	h.server.engine = torrent.NewClient("http://127.0.0.1:1").WithEngine(&awayEngine{network})
	h.server.cache = library.NewCache(h.store, h.server.engine, t.TempDir(), quiet)
}

func recordDownload(t *testing.T, h *harness, hash string, episode int, size, held int64, complete bool) {
	t.Helper()
	ctx := context.Background()
	if err := h.store.RecordTorrent(ctx, store.TorrentRecord{
		InfoHash: hash, EngineID: episode, Name: fmt.Sprintf("Show - %02d.mkv", episode), AnimeID: 1, EpKey: fmt.Sprint(episode),
		FilePath: fmt.Sprintf("Show - %02d.mkv", episode), TotalSize: size,
	}); err != nil {
		t.Fatal(err)
	}
	if err := h.store.SetCacheBytes(ctx, hash, 0, held, complete); err != nil {
		t.Fatal(err)
	}
}

func TestDownloadsSayTheyWaitForTheNetwork(t *testing.T) {
	const half, whole = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", "cccccccccccccccccccccccccccccccccccccccc"
	h, _ := downloadsHarness(t)
	recordDownload(t, h, half, 2, 1000, 430, false)
	recordDownload(t, h, whole, 3, 1000, 990, true)

	if _, body := h.call(t, "GET", "/api/downloads", ""); body["engine"] != nil {
		t.Fatalf("engine = %v with the engine answering", body["engine"])
	}

	for _, c := range []struct {
		network torrent.Network
		adapter any
	}{
		{torrent.Network{Adapter: "ProtonVPN", Waiting: true}, "ProtonVPN"},
		{torrent.Network{Adapter: "ProtonVPN"}, nil},
		{torrent.Network{}, nil},
	} {
		engineAway(t, h, c.network)
		code, body := h.call(t, "GET", "/api/downloads", "")
		engine, ok := body["engine"].(map[string]any)
		if code != http.StatusOK || !ok || engine["adapter"] != c.adapter {
			t.Fatalf("%+v: HTTP %d, engine = %v, want adapter %v", c.network, code, body["engine"], c.adapter)
		}
		seen := 0
		for _, raw := range body["items"].([]any) {
			d := raw.(map[string]any)
			switch d["infoHash"] {
			case half:
				seen++
				if d["paused"] != true || d["waiting"] != true || d["percent"] != float64(43) {
					t.Errorf("unfinished row: paused %v, waiting %v, percent %v", d["paused"], d["waiting"], d["percent"])
				}
			case whole, heldHash:
				seen++
				if d["paused"] != false || d["waiting"] != nil || d["percent"] != float64(100) {
					t.Errorf("finished row: paused %v, waiting %v, percent %v", d["paused"], d["waiting"], d["percent"])
				}
			}
		}
		if seen != 3 {
			t.Errorf("%d of 3 downloads listed", seen)
		}
	}
}

func TestClearSaysWhenNothingCouldBeDeleted(t *testing.T) {
	h, _ := downloadsHarness(t)
	for _, c := range []struct {
		network torrent.Network
		want    string
	}{
		{torrent.Network{Adapter: "ProtonVPN", Waiting: true}, "waiting for ProtonVPN"},
		{torrent.Network{}, "didn't answer"},
	} {
		engineAway(t, h, c.network)
		code, body := h.call(t, "POST", "/api/downloads/clear?scope=completed", "")
		if text, _ := body["error"].(string); code < 400 || !strings.Contains(text, c.want) || body["failed"] != float64(1) {
			t.Errorf("clear answered %d %v, want an error with %q", code, body, c.want)
		}
	}
	if entries, _ := h.store.CacheEntries(context.Background()); len(entries) != 1 {
		t.Errorf("%d records left, want the one that could not be deleted", len(entries))
	}
}

func TestClearSaysHowManyStayed(t *testing.T) {
	const stuck = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
	h, _ := downloadsHarness(t)
	recordDownload(t, h, stuck, 2, 1000, 1000, true)
	dir := t.TempDir()
	mux := http.NewServeMux()
	mux.HandleFunc("GET /torrents", func(w http.ResponseWriter, r *http.Request) {
		json.NewEncoder(w).Encode(map[string]any{"torrents": []map[string]any{{"id": 1, "info_hash": heldHash}, {"id": 2, "info_hash": stuck}}})
	})
	mux.HandleFunc("GET /torrents/{id}", func(w http.ResponseWriter, r *http.Request) {
		json.NewEncoder(w).Encode(map[string]any{"output_folder": filepath.Join(dir, "show")})
	})
	mux.HandleFunc("POST /torrents/{id}/delete", func(w http.ResponseWriter, r *http.Request) {
		if r.PathValue("id") == "2" {
			w.WriteHeader(http.StatusServiceUnavailable)
		}
		fmt.Fprint(w, "{}")
	})
	srv := httptest.NewServer(mux)
	t.Cleanup(srv.Close)
	h.server.cache = library.NewCache(h.store, torrent.NewClient(srv.URL), dir, quiet)

	code, body := h.call(t, "POST", "/api/downloads/clear", "")
	if code != http.StatusOK || body["removed"] != float64(1) || body["failed"] != float64(1) {
		t.Fatalf("clear answered %d %v, want 1 removed and 1 failed", code, body)
	}
}

func TestClearGoesOnWhenThePageCloses(t *testing.T) {
	h, eng := downloadsHarness(t)
	ctx, leave := context.WithCancel(context.Background())
	leave()
	req := httptest.NewRequest("POST", "/api/downloads/clear", nil).WithContext(ctx)
	req.RemoteAddr, req.Host = "127.0.0.1:12345", "127.0.0.1:4321"
	rec := httptest.NewRecorder()
	h.handler.ServeHTTP(rec, req)
	if entries, _ := h.store.CacheEntries(context.Background()); len(entries) != 0 || !eng.did("delete") {
		t.Fatalf("%d downloads left after the page closed (HTTP %d %s)", len(entries), rec.Code, rec.Body.String())
	}
}

func TestCacheSaysWhenTheEpisodesFolderIsAway(t *testing.T) {
	dir := filepath.Join(t.TempDir(), "episodes")
	if err := os.Mkdir(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	h := newHarness(t, config.Config{CacheDir: dir}, nil)
	h.server.cache = library.NewCache(h.store, nil, dir, quiet)
	if _, body := h.call(t, "GET", "/api/cache", ""); body["away"] != nil {
		t.Fatalf("away = %v with the folder in place", body["away"])
	}
	if err := os.Remove(dir); err != nil {
		t.Fatal(err)
	}
	if code, body := h.call(t, "GET", "/api/cache", ""); code != http.StatusOK || body["away"] != true {
		t.Fatalf("HTTP %d, away = %v with the folder gone", code, body["away"])
	}
}

func TestDownloadsStayWhileTheirDriveIsAway(t *testing.T) {
	h, _ := downloadsHarness(t)
	dir := filepath.Join(t.TempDir(), "drive", "episodes")
	h.server.cfg.CacheDir = dir
	h.server.cache = library.NewCache(h.store, nil, dir, quiet)
	for _, call := range [][3]string{
		{"DELETE", "/api/downloads/" + heldHash, ""},
		{"POST", "/api/setup/show", `{"which":"cache"}`},
	} {
		code, body := h.call(t, call[0], call[1], call[2])
		if text, _ := body["error"].(string); code != http.StatusServiceUnavailable || text != episodesAway {
			t.Errorf("%s %s answered %d %v", call[0], call[1], code, body)
		}
	}
	if entries, _ := h.store.CacheEntries(context.Background()); len(entries) != 1 {
		t.Errorf("%d records left, want the download whose files are on the missing drive", len(entries))
	}
	if _, err := os.Stat(filepath.Dir(dir)); err == nil {
		t.Error("an empty episodes folder was made in the drive's place")
	}
}

func TestShadersAreFoundInABracketFolder(t *testing.T) {
	bin := filepath.Join(t.TempDir(), "Yoru [test]", "bin")
	if err := os.MkdirAll(filepath.Join(bin, "shaders"), 0o755); err != nil {
		t.Fatal(err)
	}
	for i := range 12 {
		os.WriteFile(filepath.Join(bin, "shaders", fmt.Sprintf("%d.glsl", i)), nil, 0o644)
	}
	if s := (&Server{cfg: config.Config{BinDir: bin}}); !s.hasShaders() {
		t.Error("the installed shaders are not seen, so setup offers them again")
	}
}

func TestNoAdaptersIsAnEmptyList(t *testing.T) {
	for _, cards := range [][]netlist.Card{nil, {{Name: "Wi-Fi"}}} {
		raw, err := json.Marshal(map[string]any{"adapters": describe(cards)})
		if err != nil || string(raw) != `{"adapters":[]}` {
			t.Errorf("%d cards: %s, %v", len(cards), raw, err)
		}
	}
}
