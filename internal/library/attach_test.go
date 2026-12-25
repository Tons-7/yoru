package library

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"

	"yoru/internal/db"
	"yoru/internal/indexer"
	"yoru/internal/score"
	"yoru/internal/store"
	"yoru/internal/torrent"
)

type fakeEngine struct {
	mu       sync.Mutex
	dead     map[string]bool
	slow     map[string]time.Duration
	ids      map[int]string
	finished map[string]bool
	folder   string
	added    []string
	deleted  []string
	filed    []string
	next     int

	trickle  map[string]time.Duration
	stuck    map[string]bool
	addedAt  map[string]time.Time
	paused   map[int]bool
	included map[int][]bool
	progress map[int][]int64
	onAdd    func(hash string)
	warning  string
	sent     []string
	refuses  bool
	packs    map[string][]torrent.File
}

func newFakeEngine(dead ...string) *fakeEngine {
	f := &fakeEngine{dead: map[string]bool{}, slow: map[string]time.Duration{},
		ids: map[int]string{}, finished: map[string]bool{},
		trickle: map[string]time.Duration{}, stuck: map[string]bool{}, addedAt: map[string]time.Time{},
		paused: map[int]bool{}, included: map[int][]bool{}}
	for _, h := range dead {
		f.dead[h] = true
	}
	return f
}

func (f *fakeEngine) handler() http.Handler {
	mux := http.NewServeMux()

	mux.HandleFunc("GET /torrents", func(w http.ResponseWriter, r *http.Request) {
		f.mu.Lock()
		held := make([]map[string]any, 0, len(f.ids))
		for id, hash := range f.ids {
			held = append(held, map[string]any{"id": id, "info_hash": hash, "name": hash})
		}
		f.mu.Unlock()
		json.NewEncoder(w).Encode(map[string]any{"torrents": held})
	})

	mux.HandleFunc("POST /torrents", func(w http.ResponseWriter, r *http.Request) {
		body, _ := io.ReadAll(r.Body)
		hash := hashOf(string(body))
		name := "Frieren - 01.mkv"
		if m := magnetName.FindStringSubmatch(string(body)); m != nil {
			if dn, err := url.QueryUnescape(m[1]); err == nil && dn != "" {
				name = dn
			}
		}
		file := name
		if !strings.HasSuffix(strings.ToLower(file), ".mkv") {
			file += ".mkv"
		}

		f.mu.Lock()
		id := 0
		if r.URL.Query().Get("list_only") != "true" {
			f.next++
			id = f.next
			f.ids[id] = hash
			f.added = append(f.added, hash)
			f.addedAt[hash] = time.Now()
		}
		onAdd := f.onAdd
		f.mu.Unlock()
		if onAdd != nil && id != 0 {
			onAdd(hash)
		}

		files := []map[string]any{{"name": file, "components": []string{file}, "length": 1 << 30, "included": true}}
		if pack := f.packs[hash]; len(pack) > 0 {
			files = packed(pack)
		}

		json.NewEncoder(w).Encode(map[string]any{
			"id":      id,
			"details": map[string]any{"info_hash": hash, "name": name, "files": files},
		})
	})

	mux.HandleFunc("GET /torrents/{id}/stats/v1", func(w http.ResponseWriter, r *http.Request) {
		var id int
		fmt.Sscanf(r.PathValue("id"), "%d", &id)
		f.mu.Lock()
		hash := f.ids[id]
		done := f.finished[hash]
		trickling, stuck := f.trickle[hash] > 0, f.stuck[hash]
		since := time.Since(f.addedAt[hash])
		included, progress, warning := f.included[id], f.progress[id], f.warning
		f.mu.Unlock()
		state := "live"
		if f.isPaused(id) {
			state = "paused"
		}
		out := map[string]any{
			"state": state, "progress_bytes": 0, "total_bytes": 1 << 30, "finished": done, "warning": warning,
		}
		if included != nil {
			out["file_included"] = included
		}
		if progress != nil {
			out["file_progress"] = progress
		}
		if trickling || stuck {
			fetched := int64(0)
			if trickling {
				fetched = since.Milliseconds() * 1000
			}
			out["live"] = map[string]any{"snapshot": map[string]any{
				"fetched_bytes": fetched, "peer_stats": map[string]any{"live": 4},
			}}
		}
		json.NewEncoder(w).Encode(out)
	})

	mux.HandleFunc("GET /torrents/{id}", func(w http.ResponseWriter, r *http.Request) {
		var id int
		fmt.Sscanf(r.PathValue("id"), "%d", &id)
		f.mu.Lock()
		hash, folder := f.ids[id], f.folder
		f.mu.Unlock()
		files := []map[string]any{{"name": hash, "components": []string{hash}, "length": 1 << 30, "included": true}}
		if pack := f.packs[hash]; len(pack) > 0 {
			files = packed(pack)
		}
		json.NewEncoder(w).Encode(map[string]any{"info_hash": hash, "name": hash, "output_folder": folder, "files": files})
	})

	mux.HandleFunc("GET /torrents/{id}/stream/{file}", func(w http.ResponseWriter, r *http.Request) {
		var id int
		fmt.Sscanf(r.PathValue("id"), "%d", &id)

		f.mu.Lock()
		hash := f.ids[id]
		dead := f.dead[hash]
		delay := f.slow[hash]
		if t := f.trickle[hash]; t > 0 {
			delay = max(0, t-time.Since(f.addedAt[hash]))
		}
		stuck := f.stuck[hash]
		f.mu.Unlock()

		if stuck {
			<-r.Context().Done()
			return
		}

		if dead {
			if hj, ok := w.(http.Hijacker); ok {
				conn, _, err := hj.Hijack()
				if err == nil {
					conn.Close()
					return
				}
			}
		}
		if delay > 0 {
			select {
			case <-time.After(delay):
			case <-r.Context().Done():
				return
			}
		}
		w.Write(make([]byte, 4<<20))
		f.mu.Lock()
		f.sent = append(f.sent, hash)
		f.mu.Unlock()
	})

	for _, action := range []string{"pause", "start"} {
		mux.HandleFunc("POST /torrents/{id}/"+action, func(w http.ResponseWriter, r *http.Request) {
			var id int
			fmt.Sscanf(r.PathValue("id"), "%d", &id)
			f.mu.Lock()
			f.paused[id] = action == "pause"
			f.mu.Unlock()
			w.Write([]byte(`{}`))
		})
	}

	for _, verb := range []string{"include", "exclude"} {
		mux.HandleFunc("POST /torrents/{id}/files/{file}/"+verb, func(w http.ResponseWriter, r *http.Request) {
			f.mu.Lock()
			f.filed = append(f.filed, r.PathValue("id")+"/"+r.PathValue("file")+" "+verb)
			f.mu.Unlock()
			w.Write([]byte(`{}`))
		})
	}

	mux.HandleFunc("POST /torrents/{id}/delete", func(w http.ResponseWriter, r *http.Request) {
		var id int
		fmt.Sscanf(r.PathValue("id"), "%d", &id)

		f.mu.Lock()
		if f.refuses {
			f.mu.Unlock()
			http.Error(w, "in use", http.StatusInternalServerError)
			return
		}
		f.deleted = append(f.deleted, f.ids[id])
		f.mu.Unlock()
		w.Write([]byte(`{}`))
	})

	return mux
}

func packed(pack []torrent.File) (files []map[string]any) {
	for _, inside := range pack {
		files = append(files, map[string]any{"name": inside.Name, "components": strings.Split(inside.Name, "/"), "length": inside.Length, "included": true})
	}
	return files
}

func (f *fakeEngine) isPaused(id int) bool {
	f.mu.Lock()
	defer f.mu.Unlock()
	return f.paused[id]
}

func (f *fakeEngine) wasDeleted(hash string) bool {
	f.mu.Lock()
	defer f.mu.Unlock()
	return slices.Contains(f.deleted, hash)
}

var magnetName = regexp.MustCompile(`[?&]dn=([^&"\s]+)`)

func hashOf(magnet string) string {
	const marker = "urn:btih:"
	_, after, ok := strings.Cut(magnet, marker)
	if !ok {
		return ""
	}
	rest := after
	if cut := strings.IndexByte(rest, '&'); cut >= 0 {
		rest = rest[:cut]
	}
	return rest
}

type fixedIndexer struct{ results []indexer.Torrent }

func (fixedIndexer) Name() string { return "fixed" }
func (f fixedIndexer) Search(context.Context, indexer.Query) ([]indexer.Torrent, error) {
	return f.results, nil
}

func release(hash, title string, seeders int) indexer.Torrent {
	return indexer.Torrent{
		Title: title, InfoHash: hash, Seeders: seeders, SeedersKnown: true,
		Size: 1 << 30, Category: "1_2", Indexer: "fixed",
	}
}

func newPlayback(t *testing.T, engine *fakeEngine, results []indexer.Torrent) *Playback {
	t.Helper()

	srv := httptest.NewServer(engine.handler())
	t.Cleanup(srv.Close)

	dir, err := os.MkdirTemp("", "yoru-playback-")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		for range 50 {
			if os.RemoveAll(dir) == nil {
				return
			}
			time.Sleep(100 * time.Millisecond)
		}
	})
	conn, err := db.Open(filepath.Join(dir, "test.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { conn.Close() })
	if err := conn.Migrate(); err != nil {
		t.Fatal(err)
	}

	st := store.New(conn)
	episodes := 28
	err = func() error {
		_, err := st.ImportList(context.Background(),
			[]store.Anime{{ID: 1, Romaji: "Sousou no Frieren", Synonyms: "[]", Genres: "[]", Episodes: &episodes}},
			nil, store.ImportMerge)
		return err
	}()
	if err != nil {
		t.Fatal(err)
	}

	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	finder := NewFinder(st, fixedIndexer{results: results}, log)
	return NewPlayback(st, finder, torrent.NewClient(srv.URL), nil, t.TempDir(), log)
}

const (
	deadHash  = "1111111111111111111111111111111111111111"
	goodHash  = "2222222222222222222222222222222222222222"
	otherHash = "3333333333333333333333333333333333333333"
)

func TestAttachRemovesReleasesThatNeverDeliver(t *testing.T) {
	engine := newFakeEngine(deadHash)
	p := newPlayback(t, engine, []indexer.Torrent{
		release(deadHash, "[Dead] Sousou no Frieren - 01 [1080p].mkv", 900),
		release(goodHash, "[Live] Sousou no Frieren - 01 [1080p].mkv", 50),
	})

	_, _, live, _, _, err := p.attach(context.Background(), PlayRequest{
		AnimeID: 1, Episode: 1, Season: 1, Prefs: score.DefaultPreferences(),
	})
	if err != nil {
		t.Fatalf("attach: %v", err)
	}
	if live == nil {
		t.Fatal("no torrent returned")
	}

	if !engine.wasDeleted(deadHash) {
		t.Error("the release that delivered nothing was left downloading")
	}
	if engine.wasDeleted(goodHash) {
		t.Error("the release that worked was deleted")
	}
}

func TestAttachRemovesAReleaseAdoptedWhileItWasTried(t *testing.T) {
	engine := newFakeEngine(deadHash)
	p := newPlayback(t, engine, []indexer.Torrent{
		release(deadHash, "[Dead] Sousou no Frieren - 01 [1080p].mkv", 900),
		release(goodHash, "[Live] Sousou no Frieren - 01 [1080p].mkv", 50),
	})
	ctx := context.Background()

	swept := false
	engine.onAdd = func(hash string) {
		if hash != deadHash {
			return
		}
		swept = true
		if err := p.store.TrackTorrent(ctx, deadHash, 1, "[Dead] Sousou no Frieren - 01 [1080p].mkv"); err != nil {
			t.Error(err)
		}
	}

	if _, _, _, _, _, err := p.attach(ctx, PlayRequest{
		AnimeID: 1, Episode: 1, Season: 1, Prefs: score.DefaultPreferences(),
	}); err != nil {
		t.Fatalf("attach: %v", err)
	}
	if !swept {
		t.Fatal("the dead release was never added")
	}

	if !engine.wasDeleted(deadHash) {
		t.Error("the adopted release that delivered nothing was left downloading")
	}
	if p.store.HasTorrent(ctx, deadHash) {
		t.Error("its record outlived it, so the downloads list still shows it")
	}
}

func TestDiscardKeepsADownloadOnRecordForAnEpisode(t *testing.T) {
	engine := newFakeEngine()
	p := newPlayback(t, engine, nil)
	ctx := context.Background()
	engine.ids[7] = goodHash
	if err := p.store.RecordTorrent(ctx, store.TorrentRecord{
		InfoHash: goodHash, EngineID: 7, Name: "held", AnimeID: 1, EpKey: "1", FilePath: "held.mkv", TotalSize: 100,
	}); err != nil {
		t.Fatal(err)
	}

	p.discard(ctx, 7, goodHash)
	if engine.wasDeleted(goodHash) || !p.store.HasTorrent(ctx, goodHash) {
		t.Error("a download recorded for an episode was removed")
	}
}

func TestAttachKeepsReleasesTheEngineAlreadyHeld(t *testing.T) {
	engine := newFakeEngine(deadHash)
	engine.ids[99] = deadHash

	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Method == http.MethodGet && r.URL.Path == "/torrents" {
			json.NewEncoder(w).Encode(map[string]any{"torrents": []map[string]any{
				{"id": 99, "info_hash": deadHash, "name": "already here"},
			}})
			return
		}
		engine.handler().ServeHTTP(w, r)
	}))
	t.Cleanup(srv.Close)

	conn, _ := db.Open(filepath.Join(t.TempDir(), "test.db"))
	t.Cleanup(func() { conn.Close() })
	conn.Migrate()
	st := store.New(conn)
	episodes := 28
	st.ImportList(context.Background(),
		[]store.Anime{{ID: 1, Romaji: "Sousou no Frieren", Synonyms: "[]", Genres: "[]", Episodes: &episodes}},
		nil, store.ImportMerge)

	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	finder := NewFinder(st, fixedIndexer{results: []indexer.Torrent{
		release(deadHash, "[Dead] Sousou no Frieren - 01 [1080p].mkv", 900),
		release(goodHash, "[Live] Sousou no Frieren - 01 [1080p].mkv", 50),
	}}, log)
	p := NewPlayback(st, finder, torrent.NewClient(srv.URL), nil, t.TempDir(), log)

	if _, _, _, _, _, err := p.attach(context.Background(), PlayRequest{
		AnimeID: 1, Episode: 1, Season: 1, Prefs: score.DefaultPreferences(),
	}); err != nil {
		t.Fatalf("attach: %v", err)
	}

	if engine.wasDeleted(deadHash) {
		t.Error("deleted a download the engine already held")
	}
}

func TestPickedReleaseIsWaitedForWhereAnAutomaticOneIsDropped(t *testing.T) {
	old := peerProbeDeadline
	peerProbeDeadline = 200 * time.Millisecond
	t.Cleanup(func() { peerProbeDeadline = old })

	results := []indexer.Torrent{release(goodHash, "[Slow] Sousou no Frieren - 01 [1080p].mkv", 3)}
	ctx := context.Background()

	engine := newFakeEngine()
	engine.slow[goodHash] = 900 * time.Millisecond
	automatic := newPlayback(t, engine, results)
	if _, _, _, _, _, err := automatic.attach(ctx, PlayRequest{
		AnimeID: 1, Episode: 1, Season: 1, Prefs: score.DefaultPreferences(),
	}); err == nil {
		t.Fatal("an automatic pick with no peers was waited on; the time belongs to the next candidate")
	}

	engine = newFakeEngine()
	engine.slow[goodHash] = 900 * time.Millisecond
	picked := newPlayback(t, engine, results)
	rel, _, live, _, _, err := picked.attach(ctx, PlayRequest{
		AnimeID: 1, Episode: 1, Season: 1, Prefs: score.DefaultPreferences(), InfoHash: goodHash,
	})
	if err != nil || live == nil || rel.Torrent.InfoHash != goodHash {
		t.Fatalf("the picked release was given up on: %v", err)
	}
}

func TestAttachPrefersBetterReleaseEvenWhenSlower(t *testing.T) {
	old := raceStagger
	raceStagger = 10 * time.Millisecond
	t.Cleanup(func() { raceStagger = old })

	engine := newFakeEngine()
	engine.slow[goodHash] = 400 * time.Millisecond

	p := newPlayback(t, engine, []indexer.Torrent{
		release(goodHash, "[Best] Sousou no Frieren - 01 [1080p BluRay].mkv", 900),
		release(otherHash, "[Worse] Sousou no Frieren - 01 [720p].mkv", 50),
	})

	rel, _, live, _, _, err := p.attach(context.Background(), PlayRequest{
		AnimeID: 1, Episode: 1, Season: 1, Prefs: score.DefaultPreferences(),
	})
	if err != nil {
		t.Fatalf("attach: %v", err)
	}
	if live == nil {
		t.Fatal("no torrent returned")
	}
	if rel.Torrent.InfoHash != goodHash {
		t.Fatalf("took the faster-but-worse release %s, want the better %s", rel.Torrent.InfoHash, goodHash)
	}

	deadline := time.Now().Add(2 * time.Second)
	for time.Now().Before(deadline) && !engine.wasDeleted(otherHash) {
		time.Sleep(20 * time.Millisecond)
	}
	if !engine.wasDeleted(otherHash) {
		t.Error("the worse release warmed in the race was not discarded")
	}
	if engine.wasDeleted(goodHash) {
		t.Error("the chosen release was discarded")
	}
}

func TestPrepareResolvesWithoutTouchingTheEngine(t *testing.T) {
	engine := newFakeEngine()
	srv := httptest.NewServer(engine.handler())
	t.Cleanup(srv.Close)

	conn, _ := db.Open(filepath.Join(t.TempDir(), "test.db"))
	t.Cleanup(func() { conn.Close() })
	conn.Migrate()
	st := store.New(conn)
	episodes := 28
	st.ImportList(context.Background(),
		[]store.Anime{{ID: 1, Romaji: "Sousou no Frieren", Synonyms: "[]", Genres: "[]", Episodes: &episodes}},
		nil, store.ImportMerge)

	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	finder := NewFinder(st, fixedIndexer{results: []indexer.Torrent{
		release(goodHash, "[Best] Sousou no Frieren - 01 [1080p BluRay].mkv", 900),
	}}, log)
	p := NewPrefetcher(st, finder, torrent.NewClient(srv.URL), log)

	if err := p.prepare(context.Background(), 1, 1, 1, score.DefaultPreferences()); err != nil {
		t.Fatalf("prepare: %v", err)
	}

	engine.mu.Lock()
	added := append([]string(nil), engine.added...)
	engine.mu.Unlock()
	if len(added) != 0 {
		t.Errorf("prepare added torrents to the engine: %v", added)
	}

	rel, ok := p.TakePrepared(1, 1)
	if !ok {
		t.Fatal("the resolved release was not cached for play to use")
	}
	if rel.Torrent.InfoHash != goodHash {
		t.Errorf("cached the wrong release: %s", rel.Torrent.InfoHash)
	}
	if _, again := p.TakePrepared(1, 1); again {
		t.Error("the cached release was not consumed")
	}
}

func TestAttachUsesThePreparedRelease(t *testing.T) {
	engine := newFakeEngine()
	p := newPlayback(t, engine, nil)

	pref := NewPrefetcher(nil, nil, nil, slog.New(slog.NewTextHandler(io.Discard, nil)))
	pref.prepared[prepareKey(1, 1)] = preparedRelease{
		result: score.Result{Candidate: score.Candidate{Torrent: release(goodHash, "[Best] Sousou no Frieren - 01 [1080p].mkv", 900)}},
		at:     time.Now(),
	}
	p.WithPrefetcher(pref)

	rel, _, live, _, _, err := p.attach(context.Background(), PlayRequest{
		AnimeID: 1, Episode: 1, Season: 1, Prefs: score.DefaultPreferences(),
	})
	if err != nil {
		t.Fatalf("attach did not use the prepared release (fell through to an empty search): %v", err)
	}
	if live == nil || rel.Torrent.InfoHash != goodHash {
		t.Fatalf("attached the wrong release: %+v", rel.Torrent.InfoHash)
	}
	if _, ok := pref.TakePrepared(1, 1); ok {
		t.Error("the prepared release was not consumed by attach")
	}
}

func TestPlayReaddsAKeptDownloadTheEngineLost(t *testing.T) {
	engine := newFakeEngine()
	p := newPlayback(t, engine, nil)
	ctx := context.Background()
	if err := p.store.RecordTorrent(ctx, store.TorrentRecord{InfoHash: goodHash, Name: "[Live] Sousou no Frieren - 01 [1080p].mkv",
		AnimeID: 1, EpKey: "1", FilePath: "Frieren - 01.mkv", TotalSize: 1 << 30}); err != nil {
		t.Fatal(err)
	}
	if err := p.store.SetCacheBytes(ctx, goodHash, 0, 1<<30, true); err != nil {
		t.Fatal(err)
	}
	session, ok, err := p.reattach(ctx, PlayRequest{AnimeID: 1, Episode: 1, Season: 1, Prefs: score.DefaultPreferences()})
	if err != nil || !ok || session == nil {
		t.Fatalf("reattach = %v, %v, %v; want the kept download played", session, ok, err)
	}
	if !wasAdded(engine, goodHash) {
		t.Fatal("the kept download the engine lost was not added back")
	}
	if session.InfoHash != goodHash {
		t.Errorf("playing %s, want the kept release", session.InfoHash)
	}
}

func TestADubChoiceNeverPlaysTheJapaneseFile(t *testing.T) {
	engine := newFakeEngine()
	p := newPlayback(t, engine, nil)
	ctx := context.Background()
	path := filepath.Join(t.TempDir(), "Sousou no Frieren - 01.mkv")
	if err := os.WriteFile(path, []byte("episode"), 0o644); err != nil {
		t.Fatal(err)
	}
	if _, err := p.store.SaveLocalFiles(ctx, 1, []store.LocalFile{{Path: path, Size: 7, AnimeID: 1, Episode: 1, Confidence: 1}}); err != nil {
		t.Fatal(err)
	}
	prefs := score.DefaultPreferences()
	prefs.Audio = "dub"
	session, err := p.Start(ctx, PlayRequest{AnimeID: 1, Episode: 1, Season: 1, AudioChosen: true, Prefs: prefs})
	if err == nil || session != nil || !strings.Contains(err.Error(), "Your own file has the other audio") {
		t.Fatalf("Start = %+v, %v; want nothing played and the own file mentioned", session, err)
	}
}
