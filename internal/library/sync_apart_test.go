package library

import (
	"context"
	"errors"
	"io"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"yoru/internal/anilist"
	"yoru/internal/store"
)

func (a *aniServer) saved() int {
	a.mu.Lock()
	defer a.mu.Unlock()
	return len(a.saves)
}

func bothSites(t *testing.T) (*Sync, *store.Store, *aniServer, *malServer) {
	t.Helper()
	ani := &aniServer{list: emptyList}
	s, st := newAniSync(t, ani)
	up := &malServer{list: `{"data":[],"paging":{}}`, release: make(chan struct{})}
	up.free = sync.OnceFunc(func() { close(up.release) })
	m, _ := newMALSync(t, up)
	t.Cleanup(up.free)
	m.store = st
	if err := st.Pulled(t.Context(), malTracker); err != nil {
		t.Fatal(err)
	}
	return s.WithMAL(m), st, ani, up
}

func TestAniListHearsOfAChangeWhileMyAnimeListHangs(t *testing.T) {
	s, st, ani, up := bothSites(t)
	addAnime(t, st, 100, 900, 12)
	st.MarkWatched(t.Context(), 100, 4)

	done := make(chan error, 1)
	go func() { done <- s.PushOne(context.Background(), 100) }()
	eventually(t, "MyAnimeList to be asked", func() bool { return len(up.pushed()) == 1 })
	eventually(t, "AniList to get the change while MyAnimeList hangs", func() bool { return ani.saved() == 1 })
	up.free()
	if err := <-done; err != nil {
		t.Fatal(err)
	}
}

func TestAWatchedEpisodeDoesNotWaitForEitherSite(t *testing.T) {
	s, st, ani, up := bothSites(t)
	hold := make(chan struct{})
	ani.refuse = func(string, map[string]any) int { <-hold; return 0 }
	addAnime(t, st, 100, 900, 12)

	answered := make(chan error, 1)
	go func() { answered <- s.Watched(t.Context(), 100, 4) }()
	select {
	case err := <-answered:
		if err != nil {
			t.Fatal(err)
		}
	case <-time.After(5 * time.Second):
		close(hold)
		up.free()
		t.Fatal("the last report of an episode waited for the sites")
	}
	close(hold)
	up.free()
	s.sending.Wait()
	if p := up.pushed(); len(p) != 1 || p[0].Get("num_watched_episodes") != "4" {
		t.Fatalf("MyAnimeList got %v, want episode 4", p)
	}
	if ani.saved() != 1 {
		t.Fatalf("AniList got %d saves, want 1", ani.saved())
	}
}

func TestRemovingAShowWaitsForOneMyAnimeListPushNotForAll(t *testing.T) {
	s, st, _, up := bothSites(t)
	for i := 1; i <= 6; i++ {
		addAnime(t, st, i, 900+i, 12)
		st.MarkWatched(t.Context(), i, i)
	}
	ran := make(chan error, 1)
	go func() { _, err := s.mal.Run(context.Background()); ran <- err }()
	eventually(t, "the first push", func() bool { return len(up.pushed()) == 1 })

	closed, leave := context.WithCancel(t.Context())
	removed := make(chan error, 1)
	go func() { removed <- s.Remove(closed, 6) }()
	time.Sleep(100 * time.Millisecond)
	leave()
	up.release <- struct{}{}
	up.release <- struct{}{}
	select {
	case err := <-removed:
		if err != nil {
			t.Fatalf("the removal stopped half way: %v", err)
		}
	case <-time.After(5 * time.Second):
		up.free()
		t.Fatal("removing a show waits for the whole batch")
	}
	up.free()
	if err := <-ran; err != nil {
		t.Fatal(err)
	}
	if e := malRow(t, st, 6); e.AnimeID != 0 {
		t.Fatal("the show is still on the list")
	}
	for _, p := range up.pushed() {
		if p.Get("num_watched_episodes") == "6" {
			t.Fatal("the removed show was sent to MyAnimeList again")
		}
	}
}

func TestABatchReadsAgainWhatChangedAfterItsList(t *testing.T) {
	old := malList(malEntry(901, 3, 0, "watching", time.Now().Add(-time.Hour)))
	up := &malServer{list: old}
	s, st := newMALSync(t, up)
	ctx := t.Context()
	addAnime(t, st, 1, 901, 12)
	pull(t, s)
	st.MarkWatched(ctx, 1, 4)

	up.listing = make(chan struct{})
	ran := make(chan error, 1)
	go func() { _, err := s.Run(context.Background()); ran <- err }()
	<-up.listing
	if err := s.PushOne(ctx, 1); err != nil {
		t.Fatal(err)
	}
	st.MarkWatched(ctx, 1, 5)
	up.mu.Lock()
	up.held = `{"id":901,"num_episodes":12,"my_list_status":{"status":"watching","score":0,"num_episodes_watched":9,"updated_at":"` +
		time.Now().Add(time.Minute).UTC().Format(time.RFC3339) + `"}}`
	up.mu.Unlock()
	up.listing <- struct{}{}
	if err := <-ran; err != nil {
		t.Fatal(err)
	}
	p := up.pushed()
	if len(p) != 1 || p[0].Get("num_watched_episodes") != "4" {
		t.Fatalf("sent %v, want 4 alone: episode 9 on the site is newer", p)
	}
	if e := malRow(t, st, 1); e.Progress != 9 {
		t.Fatalf("Yoru holds %d, want 9 from the site", e.Progress)
	}
}

func TestRemovingAShowDoesNotWaitForTheBackgroundSyncsTurn(t *testing.T) {
	var lists atomic.Int32
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		body, _ := io.ReadAll(r.Body)
		w.Header().Set("X-RateLimit-Remaining", "5")
		switch {
		case strings.Contains(string(body), "MediaListCollection"):
			lists.Add(1)
			io.WriteString(w, emptyList)
		default:
			io.WriteString(w, `{"data":{"DeleteMediaListEntry":{"deleted":true}}}`)
		}
	}))
	t.Cleanup(srv.Close)
	st := openStore(t)
	st.SetSetting(t.Context(), "anilist.user_id", "1")
	al := anilist.New(discard(), anilist.WithEndpoint(srv.URL))
	al.SetToken("tok")
	s := NewSync(st, al, discard()).WithImporter(NewImporter(st, al, discard()))
	addAnime(t, st, 1, 0, 12)
	addAnime(t, st, 2, 0, 12)
	st.MarkWatched(t.Context(), 1, 3)
	st.MarkWatched(t.Context(), 2, 3)

	ctx, stop := context.WithCancel(t.Context())
	ran := make(chan struct{})
	go func() { s.Run(ctx); close(ran) }()
	defer func() { stop(); <-ran }()
	eventually(t, "the background sync to read the list", func() bool { return lists.Load() == 1 })
	time.Sleep(300 * time.Millisecond)

	removed := make(chan error, 1)
	go func() { removed <- s.Remove(context.Background(), 2) }()
	select {
	case err := <-removed:
		if err != nil {
			t.Fatal(err)
		}
	case <-time.After(10 * time.Second):
		t.Fatal("removing a show waits while the background sync lets people go first")
	}
}

func TestFavouritesStayAsTheyAreWithCheckingOff(t *testing.T) {
	s, st, up := favSync(t, 200)
	ctx := t.Context()
	s.WithPulls(func(context.Context) bool { return false })
	st.SetBookmark(ctx, 300, store.Bookmark{Favourite: true})
	if _, err := s.Run(ctx); err != nil {
		t.Fatal(err)
	}
	if got := up.toggles(); len(got) != 1 || got[0] != 300 {
		t.Fatalf("toggled %v, want the favourite made here sent", got)
	}
	if favourited(t, st, 200) {
		t.Fatal("a favourite of the site was brought in though checking is off")
	}
	up.setFavourites()
	if _, err := s.Run(ctx); err != nil {
		t.Fatal(err)
	}
	if !favourited(t, st, 300) {
		t.Fatal("a favourite was taken away though checking is off")
	}
}

func TestARefusedLoginInFavouritesAsksForAReconnect(t *testing.T) {
	s, st, up := favSync(t)
	ctx := t.Context()
	up.refuse = func(query string, _ map[string]any) int {
		if strings.Contains(query, "query Favourites(") {
			return http.StatusUnauthorized
		}
		return 0
	}
	if _, err := s.Run(ctx); !errors.Is(err, ErrReconnect) {
		t.Fatalf("err = %v, want a reconnect", err)
	}
	if v, _ := st.Setting(ctx, AuthErrorSetting); v == "" {
		t.Fatal("nothing says that AniList refused the login")
	}

	s.WithPulls(func(context.Context) bool { return false })
	if _, err := s.Run(ctx); err != nil {
		t.Fatal(err)
	}
	if v, _ := st.Setting(ctx, AuthErrorSetting); v == "" {
		t.Fatal("a sync that asked AniList nothing took the notice away")
	}
}
