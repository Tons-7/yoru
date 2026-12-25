package library

import (
	"context"
	"net/http"
	"net/http/httptest"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
	"testing"

	"yoru/internal/store"
	"yoru/internal/torrent"
)

func TestAReplacedEpisodeLeavesThePackItSharedAndTheDisk(t *testing.T) {
	engine := newFakeEngine()
	var mu sync.Mutex
	var removed []string
	mux := http.NewServeMux()
	mux.Handle("/", engine.handler())
	mux.HandleFunc("POST /torrents/{id}/files/{file}/delete", func(w http.ResponseWriter, r *http.Request) {
		mu.Lock()
		removed = append(removed, r.PathValue("id")+"/"+r.PathValue("file"))
		mu.Unlock()
		w.Header().Set("Content-Type", "application/json")
		_, _ = w.Write([]byte(`{}`))
	})
	srv := httptest.NewServer(mux)
	t.Cleanup(srv.Close)

	_, st := pausableQueue(t)
	ctx := context.Background()
	recordPack(t, st, otherHash, "2", "3")
	engine.ids[50] = otherHash
	if err := st.SetCacheBytes(ctx, otherHash, 2, 14, false); err != nil {
		t.Fatal(err)
	}
	if err := st.RecordTorrent(ctx, store.TorrentRecord{InfoHash: thirdHash, EngineID: 51,
		Name: "[Quick] Show - 02 [1080p].mkv", AnimeID: 1, EpKey: "2", FilePath: "Show - 02.mkv", TotalSize: 100}); err != nil {
		t.Fatal(err)
	}

	eps, _ := st.SupersededEpisodes(ctx)
	if !slices.Contains(eps, store.EpisodeRef{AnimeID: 1, EpKey: "2"}) {
		t.Fatalf("episodes to tidy %+v; the replaced episode of a shared pack is missing", eps)
	}

	dropSuperseded(ctx, st, torrent.NewClient(srv.URL), discard(), 1, "2", nil)
	if len(removed) != 0 {
		t.Fatalf("removed %v before the replacement was whole", removed)
	}

	if err := st.SetCacheBytes(ctx, thirdHash, 0, 100, true); err != nil {
		t.Fatal(err)
	}
	delete(engine.ids, 50)
	engine.ids[52] = thirdHash
	dropSuperseded(ctx, st, torrent.NewClient(srv.URL), discard(), 1, "2", nil)
	if left, _ := st.SupersededFiles(ctx, 1, "2"); len(left) == 0 {
		t.Fatal("forgot the old copy while its pack was out of the engine; its bytes would stay on disk uncounted")
	}

	delete(engine.ids, 52)
	engine.ids[50] = otherHash
	if _, err := NewCache(st, torrent.NewClient(srv.URL), t.TempDir(), discard()).Sweep(ctx); err != nil {
		t.Fatal(err)
	}

	if !slices.Equal(removed, []string{"50/2"}) {
		t.Errorf("file deletes %v; want episode 2's file of the pack, alone", removed)
	}
	if slices.ContainsFunc(engine.deleted, func(h string) bool { return strings.EqualFold(h, otherHash) }) {
		t.Error("the whole pack went, with the episode it still holds")
	}
	if left, _ := st.SupersededFiles(ctx, 1, "2"); len(left) != 0 {
		t.Errorf("still remembered as superseded: %+v", left)
	}
	if rec, ok, _ := st.TorrentForEpisode(ctx, 1, "3"); !ok || !strings.EqualFold(rec.InfoHash, otherHash) {
		t.Errorf("episode 3 is %+v, want it still in the pack", rec)
	}
}

func TestTheEngineIsNotAskedAboutACopyThatStillWaits(t *testing.T) {
	var asked atomic.Int32
	engine := newFakeEngine()
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		asked.Add(1)
		engine.handler().ServeHTTP(w, r)
	}))
	t.Cleanup(srv.Close)
	tc := torrent.NewClient(srv.URL)
	_, st := pausableQueue(t)
	ctx := t.Context()
	recordPack(t, st, otherHash, "2", "3")
	engine.ids[50] = otherHash
	if err := st.SetCacheBytes(ctx, otherHash, 2, 14, true); err != nil {
		t.Fatal(err)
	}
	for _, ep := range []string{"2", "3"} {
		if err := st.RecordTorrent(ctx, store.TorrentRecord{InfoHash: thirdHash + ep, Name: ep, AnimeID: 1, EpKey: ep,
			FilePath: ep + ".mkv", TotalSize: 100}); err != nil {
			t.Fatal(err)
		}
		dropSuperseded(ctx, st, tc, discard(), 1, ep, nil)
	}
	if n := asked.Load(); n != 0 {
		t.Errorf("%d requests for copies whose replacement isn't whole", n)
	}
}

func TestACopyThatJustFinishedWaitsForItsReplacement(t *testing.T) {
	for _, finished := range []bool{true, false} {
		engine := newFakeEngine()
		srv := httptest.NewServer(engine.handler())
		t.Cleanup(srv.Close)
		tc := torrent.NewClient(srv.URL)
		_, st := pausableQueue(t)
		ctx := t.Context()
		engine.finished[otherHash] = finished
		for id, hash := range map[int]string{50: otherHash, 51: thirdHash} {
			engine.ids[id] = hash
		}
		for _, hash := range []string{otherHash, thirdHash} {
			if err := st.RecordTorrent(ctx, store.TorrentRecord{InfoHash: hash, Name: hash, AnimeID: 1, EpKey: "2",
				FilePath: "2.mkv", TotalSize: 100}); err != nil {
				t.Fatal(err)
			}
		}
		dropSuperseded(ctx, st, tc, discard(), 1, "2", nil)
		if gone := engine.wasDeleted(otherHash); gone == finished {
			t.Fatalf("finished %v: deleted %v before the replacement was whole", finished, gone)
		}
		if err := st.SetCacheBytes(ctx, thirdHash, 0, 100, true); err != nil {
			t.Fatal(err)
		}
		dropSuperseded(ctx, st, tc, discard(), 1, "2", nil)
		if !engine.wasDeleted(otherHash) {
			t.Errorf("finished %v: the old copy stays after the replacement is whole", finished)
		}
	}
}
