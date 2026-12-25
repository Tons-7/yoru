package library

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"

	"yoru/internal/store"
	"yoru/internal/torrent"
)

type packEngine struct {
	mu    sync.Mutex
	posts []string
}

func slowPackQueue(t *testing.T, names ...string) (*Downloader, *store.Store, *packEngine) {
	t.Helper()
	engine := &packEngine{}
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Method == http.MethodPost || r.Method == http.MethodDelete {
			engine.mu.Lock()
			engine.posts = append(engine.posts, r.Method+" "+r.URL.Path)
			engine.mu.Unlock()
			json.NewEncoder(w).Encode(struct{}{})
			return
		}
		if strings.HasSuffix(r.URL.Path, "/stats/v1") {
			json.NewEncoder(w).Encode(map[string]any{"state": "live", "file_included": []bool{true, true, true, true, true, true}})
			return
		}
		list := make([]map[string]any, len(names))
		for i, name := range names {
			list[i] = map[string]any{"name": name, "length": 1 << 30, "included": i == 0}
		}
		json.NewEncoder(w).Encode(map[string]any{"info_hash": otherHash, "name": "pack", "files": list})
	}))
	t.Cleanup(srv.Close)
	st := prefetchStore(t)
	ctx := context.Background()
	episodes := 12
	if _, err := st.ImportList(ctx, []store.Anime{
		{ID: 1, Romaji: "Show", Synonyms: "[]", Genres: "[]", Episodes: &episodes},
		{ID: 2, Romaji: "Other", Synonyms: "[]", Genres: "[]", Episodes: &episodes},
	}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	recordPack(t, st, otherHash, "1")
	if _, err := st.Enqueue(ctx, 1, 1, []int{1, 2, 3}); err != nil {
		t.Fatal(err)
	}
	return NewDownloader(st, NewPrefetcher(st, nil, torrent.NewClient(srv.URL), discard()), nil, discard()), st, engine
}

var twoEpisodes = []string{"Show - 01.mkv", "Show - 02.mkv"}

func TestASlowPackFreesItsSlotForAnotherShow(t *testing.T) {
	d, st, _ := slowPackQueue(t, twoEpisodes...)
	if _, err := st.Enqueue(context.Background(), 2, 1, []int{1}); err != nil {
		t.Fatal(err)
	}
	if ep, _ := runningFrom(t, d, 1); ep != 1 {
		t.Fatalf("started episode %d, want 1", ep)
	}
	d.markSlow(1, 1)
	next, how, ok := d.claim(context.Background(), 1)
	if !ok || next.AnimeID != 2 {
		t.Fatalf("the freed slot went to %+v (%v); want the other show, not another episode of the slow pack", next, how)
	}
}

func TestASlowPackStartsNoMoreOfItsOwnEpisodes(t *testing.T) {
	d, _, _ := slowPackQueue(t, twoEpisodes...)
	runningFrom(t, d, 1)
	d.markSlow(1, 1)
	if ep, _ := runningFrom(t, d, 1); ep != 0 {
		t.Errorf("episode %d started on the pack that is already slow", ep)
	}
}

func TestASlowPackGetsNoRideAlongs(t *testing.T) {
	d, st, _ := slowPackQueue(t, twoEpisodes...)
	recordPack(t, st, otherHash, "1", "2")
	if _, err := st.Enqueue(context.Background(), 2, 1, []int{1}); err != nil {
		t.Fatal(err)
	}
	runningFrom(t, d, 1)
	d.markSlow(1, 1)
	if ep, _ := runningFrom(t, d, 1); ep != 1 {
		t.Fatalf("the freed slot started %d, want the other show's episode 1", ep)
	}
	if next, how, ok := d.claim(context.Background(), 1); ok {
		t.Errorf("%+v started %v on the slow pack", next, how)
	}
}

func TestASlowSingleEpisodeStillLetsTheNextOneStart(t *testing.T) {
	d, _, _ := slowPackQueue(t, "Show - 01.mkv", "Show - 01.ass", "NCOP.mkv", "Fonts/Font.ttf")
	runningFrom(t, d, 1)
	d.markSlow(1, 1)
	if ep, _ := runningFrom(t, d, 1); ep != 2 {
		t.Errorf("started %d beside a slow one-episode release with subtitles and extras, want episode 2", ep)
	}
}

func TestWaitingForAPackPutsItsEpisodeFirst(t *testing.T) {
	d, _, engine := slowPackQueue(t, twoEpisodes...)
	poll := torrent.AwaitPoll
	torrent.AwaitPoll = 5 * time.Millisecond
	t.Cleanup(func() { torrent.AwaitPoll = poll })
	asked := func() []string {
		engine.mu.Lock()
		defer engine.mu.Unlock()
		return slices.Clone(engine.posts)
	}
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	done := make(chan error, 1)
	go func() {
		done <- d.prefetch.awaitPaced(ctx, 50, time.Minute, 1, true,
			store.TorrentRecord{InfoHash: otherHash, AnimeID: 1, EpKey: "2", FileIndex: 1, TotalSize: 1 << 30})
	}()
	eventually(t, "the wanted file to be put first", func() bool { return len(asked()) > 0 })
	if got := asked(); got[0] != "POST /torrents/50/files/1/first" || slices.Contains(got, "DELETE /torrents/50/first") {
		t.Errorf("while the episode downloads the engine was asked %q", got)
	}
	cancel()
	if err := <-done; !errors.Is(err, context.Canceled) {
		t.Fatalf("awaitPaced = %v", err)
	}
	if got := asked(); got[len(got)-1] != "DELETE /torrents/50/first" {
		t.Errorf("after the download ended the engine was asked %q; want the pack back in its own order", got)
	}
}

func TestAPackDownloadsFirstTheEpisodeTheQueueWantsFirst(t *testing.T) {
	d, _, engine := slowPackQueue(t, twoEpisodes...)
	ctx := context.Background()
	p := d.prefetch
	d.mu.Lock()
	d.running[lineKey(1, "2")] = &inFlight{animeID: 1, epKey: "2"}
	d.running[lineKey(1, "3")] = &inFlight{animeID: 1, epKey: "3", along: true}
	d.running[lineKey(1, "7")] = &inFlight{animeID: 1, epKey: "7", forced: true}
	d.mu.Unlock()
	at := func(file int) *torrent.Stats { return &torrent.Stats{First: &file} }
	claim := func(ep string, file int) *leadClaim {
		c := p.claimLead("pack", store.EpisodeRef{AnimeID: 1, EpKey: ep}, file)
		p.keepLead(ctx, 50, "pack", nil)
		return c
	}

	along := claim("3", 2)
	turn := claim("2", 1)
	p.keepLead(ctx, 50, "pack", at(1))
	now := claim("7", 3)
	again := claim("7", 3)
	p.dropLead(ctx, 50, "pack", now)
	p.keepLead(ctx, 50, "pack", &torrent.Stats{})
	was := leadRetry
	leadRetry = 0
	p.keepLead(ctx, 50, "pack", &torrent.Stats{})
	leadRetry = was
	p.dropLead(ctx, 50, "pack", again)
	p.dropLead(ctx, 50, "pack", turn)
	p.dropLead(ctx, 50, "pack", along)

	engine.mu.Lock()
	defer engine.mu.Unlock()
	want := []string{
		"POST /torrents/50/files/2/first",
		"POST /torrents/50/files/1/first",
		"POST /torrents/50/files/3/first",
		"POST /torrents/50/files/3/first",
		"POST /torrents/50/files/1/first",
		"POST /torrents/50/files/2/first",
		"DELETE /torrents/50/first",
	}
	if !slices.Equal(engine.posts, want) {
		t.Errorf("engine was asked\n%s\nwant\n%s", strings.Join(engine.posts, "\n"), strings.Join(want, "\n"))
	}
}
