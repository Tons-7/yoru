package library

import (
	"context"
	"errors"
	"io"
	"net/http"
	"net/http/httptest"
	"sync/atomic"
	"testing"
	"time"

	"yoru/internal/anilist"
	"yoru/internal/metadata"
	"yoru/internal/player"
	"yoru/internal/store"
)

func TestAStartThatWasLeftOpensNoPlayer(t *testing.T) {
	p := withPack(t, newFakeEngine(), release(goodHash, "[Live] Sousou no Frieren - 01 [1080p].mkv", 50))
	p.player = &opensOnce{fakePlayer: fakePlayer{events: make(chan player.Event)}}
	left, leave := context.WithCancel(t.Context())
	leave()
	err := p.launch(left, PlayRequest{AnimeID: 1, Episode: 1, External: true}, &Session{LocalPath: "1.mkv"})
	if !errors.Is(err, context.Canceled) {
		t.Errorf("err = %v, want the start given up", err)
	}
	if running, _ := p.ExternalOpen(); running {
		t.Error("a player opened after the page was left")
	}
}

func TestReplacingStopsWhatIsDownloading(t *testing.T) {
	d, st := workerQueue(t)
	ctx := t.Context()
	if _, err := st.Enqueue(ctx, 1, 1, []int{1, 2, 3}); err != nil {
		t.Fatal(err)
	}
	if _, err := st.SetQueuedPaused(ctx, 1, "3", true); err != nil {
		t.Fatal(err)
	}
	stopped := map[string]bool{}
	for _, key := range []string{"1", "2"} {
		d.track(&inFlight{animeID: 1, epKey: key, stop: func() { stopped[key] = true }})
	}
	d.Switch(ctx, 1, []string{"1", "2", "3"}, func(key string) bool { return key == "2" })
	if !stopped["1"] || stopped["2"] {
		t.Errorf("stopped %v, want episode 1 stopped and the one playing left", stopped)
	}
	for _, q := range queued(t, st) {
		if q.State == "paused" {
			t.Errorf("episode %s is still paused", q.EpKey)
		}
	}
}

func TestEpisodePicturesLeaveTheRequestsForPeople(t *testing.T) {
	st, _, _ := catalogueStore(t, &fakeCatalogue{})
	ctx := t.Context()
	if _, err := st.ImportList(ctx, []store.Anime{{ID: 3, Romaji: "Show"}}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	if _, err := st.SaveEpisodes(ctx, 3, []metadata.Episode{{Number: 1}}); err != nil {
		t.Fatal(err)
	}
	var asked atomic.Int32
	site := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		asked.Add(1)
		w.Header().Set("X-RateLimit-Remaining", "3")
		io.WriteString(w, `{"data":{"Media":{"streamingEpisodes":[]}}}`)
	}))
	t.Cleanup(site.Close)
	ani := anilist.New(discard(), anilist.WithEndpoint(site.URL))
	if _, err := ani.StreamingEpisodes(ctx, 9); err != nil {
		t.Fatal(err)
	}
	e := NewEnricher(st, metadata.New(), discard())
	e.ani = ani
	e.stillsAsync(3)
	time.Sleep(400 * time.Millisecond)
	if n := asked.Load(); n != 1 {
		t.Errorf("%d requests, want the picture lookup to wait while few are left", n)
	}
}
