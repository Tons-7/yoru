package library

import (
	"context"
	"errors"
	"strings"
	"testing"
	"time"

	"yoru/internal/indexer"
	"yoru/internal/store"
)

type brokenIndexer struct{}

func (brokenIndexer) Name() string { return "nyaa" }
func (brokenIndexer) Search(context.Context, indexer.Query) ([]indexer.Torrent, error) {
	return nil, errors.New("nyaa: HTTP 503")
}

func previewRow(t *testing.T, w *Watcher) PreviewRow {
	t.Helper()
	rows, err := w.Preview(context.Background())
	if err != nil || len(rows) != 1 {
		t.Fatalf("rows %+v, %v; want one show", rows, err)
	}
	return rows[0]
}

func failQueued(t *testing.T, st *store.Store) {
	t.Helper()
	ctx := context.Background()
	q, ok, err := st.NextQueued(ctx)
	if err != nil || !ok {
		t.Fatalf("nothing in line: %v", err)
	}
	if err := st.FinishQueued(ctx, q.AnimeID, q.EpKey, q.InfoHash, errors.New("no peers")); err != nil {
		t.Fatal(err)
	}
}

func TestPreviewSaysWhenTheSitesCouldNotBeSearched(t *testing.T) {
	st := prefetchStore(t)
	setAiring(t, st, 5, time.Now().Add(time.Hour))
	st.SetAnimePref(context.Background(), 1, "autodownload.enabled", "true")
	w := NewWatcher(st, NewFinder(st, brokenIndexer{}, discard()), discard())
	if row := previewRow(t, w); row.State != "none" || !strings.HasPrefix(row.Reason, "couldn't search for releases") {
		t.Errorf("row %+v, want it to say the search failed", row)
	}
	w = NewWatcher(st, NewFinder(st, nil, discard()), discard())
	if row := previewRow(t, w); !strings.Contains(row.Reason, "no release sites yet") {
		t.Errorf("row %+v, want it to say there are no release sites", row)
	}
}

func TestPreviewTellsFailedAndUnfinishedDownloadsApart(t *testing.T) {
	st := prefetchStore(t)
	setAiring(t, st, 5, time.Now().Add(time.Hour))
	ctx := context.Background()
	st.SetAnimePref(ctx, 1, "autodownload.enabled", "true")
	w := watcherWith(st, release(goodHash, "[Best] Show - 04 [1080p].mkv", 500))
	if err := st.RecordFetched(ctx, goodHash, 1, 4); err != nil {
		t.Fatal(err)
	}
	if _, err := st.Enqueue(ctx, 1, 1, []int{4}); err != nil {
		t.Fatal(err)
	}
	if err := st.RecordTorrent(ctx, store.TorrentRecord{InfoHash: goodHash, EngineID: 3, Name: "Show - 04", AnimeID: 1, EpKey: "4", TotalSize: 10}); err != nil {
		t.Fatal(err)
	}
	if row := previewRow(t, w); row.State != "queued" {
		t.Errorf("still downloading, and the preview says %+v", row)
	}
	failQueued(t, st)
	if row := previewRow(t, w); row.State != "taken" {
		t.Errorf("the download failed, and the preview says %+v", row)
	}
	if err := st.SetCacheBytes(ctx, goodHash, 0, 10, true); err != nil {
		t.Fatal(err)
	}
	if row := previewRow(t, w); row.State != "have" {
		t.Errorf("the episode is on disk, and the preview says %+v", row)
	}
}

func TestChangedRulesLookForWaitingEpisodesAgain(t *testing.T) {
	w := watcherWith(prefetchStore(t))
	w.setWaiting(1, 4, true)
	w.RulesChanged()
	if w.waitingFor(1, 4) {
		t.Error("episode 4 still waits hours for its next search after the rules changed")
	}
}

func TestAnEpisodeWhoseStartNeverLoadedStillExpires(t *testing.T) {
	old := prefetchWarmCap
	prefetchWarmCap = 200 * time.Millisecond
	t.Cleanup(func() { prefetchWarmCap = old })
	ctx := context.Background()
	engine := newFakeEngine()
	engine.stuck[otherHash] = true
	p := newPlayback(t, engine, []indexer.Torrent{release(otherHash, "[Best] Sousou no Frieren - 02 [1080p].mkv", 80)})
	p = p.WithPrefetcher(NewPrefetcher(p.store, p.finder, p.torrent, discard()))
	if _, err := p.ReadyNext(ctx, 1, 1); err == nil {
		t.Fatal("a start that never loaded was called ready")
	}
	if _, held, _ := p.store.TorrentForEpisode(ctx, 1, "2"); !held {
		t.Fatal("nothing was left in Downloads, so there is nothing to expire")
	}
	if list, err := p.store.ReadiedTorrents(ctx); err != nil || len(list) != 1 || !strings.EqualFold(list[0].InfoHash, otherHash) {
		t.Fatalf("marked %+v, %v; want the download readying added to go by itself", list, err)
	}
}

func TestAFailedDownloadLeavesTheListOnceTheEpisodeArrived(t *testing.T) {
	c, st, engine := restartFixture(t, 0)
	ctx := context.Background()
	for ep, hash := range map[int]string{5: "", 6: "", 7: "wanted"} {
		var err error
		if hash == "" {
			_, err = st.Enqueue(ctx, 42, 1, []int{ep})
		} else {
			err = st.EnqueueRelease(ctx, 42, 1, ep, hash, "Show - 07 v2")
		}
		if err != nil {
			t.Fatal(err)
		}
		failQueued(t, st)
	}
	for id, r := range map[int]store.TorrentRecord{
		1: {InfoHash: "aaa", EpKey: "5"}, 2: {InfoHash: "bbb", EpKey: "7"},
	} {
		r.EngineID, r.Name, r.AnimeID, r.FilePath, r.TotalSize = id, "Show", 42, r.InfoHash, 1<<30
		engine.ids[id], engine.finished[r.InfoHash] = r.InfoHash, true
		if err := st.RecordTorrent(ctx, r); err != nil {
			t.Fatal(err)
		}
	}
	if err := c.refresh(ctx); err != nil {
		t.Fatal(err)
	}
	items, err := st.QueuedDownloads(ctx)
	if err != nil {
		t.Fatal(err)
	}
	left := map[int]bool{}
	for _, q := range items {
		left[q.Episode] = true
	}
	if left[5] || !left[6] || !left[7] {
		t.Errorf("still failed: %v; want 5 gone, 6 (nothing arrived) and 7 (another release arrived) kept", left)
	}
}
