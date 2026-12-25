package library

import (
	"context"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"slices"
	"strings"
	"testing"
	"time"

	"yoru/internal/anilist"
	"yoru/internal/store"
)

func TestOneRefusedPushDoesNotHoldUpTheRest(t *testing.T) {
	up := &aniServer{list: emptyList}
	var asked []int
	up.refuse = func(query string, vars map[string]any) int {
		if !strings.Contains(query, "SaveMediaListEntry") {
			return 0
		}
		id, _ := vars["mediaId"].(float64)
		asked = append(asked, int(id))
		if int(id) == 100 {
			return http.StatusBadRequest
		}
		return 0
	}
	sync, st := newAniSync(t, up)
	ctx := t.Context()
	st.ImportList(ctx, []store.Anime{{ID: 100, Romaji: "A"}, {ID: 200, Romaji: "B"}}, nil, store.ImportMerge)
	st.MarkWatched(ctx, 100, 1)
	st.MarkWatched(ctx, 200, 1)
	rep, err := sync.Run(ctx)
	if err != nil || rep.Pushed != 1 || rep.Failed != 1 || !slices.Contains(asked, 200) {
		t.Fatalf("report %+v, %v, asked %v; want one refused and the other pushed", rep, err, asked)
	}
	dirty, _ := st.DirtyEntries(ctx, 10)
	if len(dirty) != 1 || dirty[0].AnimeID != 100 {
		t.Fatalf("still to push %+v, want only the refused one", dirty)
	}
	st.MarkWatched(ctx, 200, 2)
	if dirty, _ = st.DirtyEntries(ctx, 10); len(dirty) != 2 || dirty[0].AnimeID != 200 {
		t.Fatalf("next in line %+v, want the one that never failed first", dirty)
	}
}

func TestAnUnreachableTrackerStopsTheRun(t *testing.T) {
	up := &aniServer{list: emptyList}
	asked := map[any]bool{}
	up.refuse = func(query string, vars map[string]any) int {
		if strings.Contains(query, "SaveMediaListEntry") {
			asked[vars["mediaId"]] = true
			return http.StatusForbidden
		}
		return 0
	}
	sync, st := newAniSync(t, up)
	ctx := t.Context()
	st.ImportList(ctx, []store.Anime{{ID: 100, Romaji: "A"}, {ID: 200, Romaji: "B"}}, nil, store.ImportMerge)
	st.MarkWatched(ctx, 100, 1)
	st.MarkWatched(ctx, 200, 1)
	rep, _ := sync.Run(ctx)
	if rep.Failed != 1 || len(asked) != 1 {
		t.Fatalf("report %+v after asking for %v, want it to stop at the first", rep, asked)
	}
	if dirty, _ := st.DirtyEntries(ctx, 10); len(dirty) != 2 {
		t.Fatalf("still to push %+v, want both", dirty)
	}
}

func TestAFavouriteThatCouldNotBeSentWaits(t *testing.T) {
	sync, st, up := favSync(t)
	ctx := t.Context()
	refused := true
	up.refuse = func(query string, _ map[string]any) int {
		if refused && strings.Contains(query, "ToggleFavourite") {
			return http.StatusBadRequest
		}
		return 0
	}
	for _, id := range []int{100, -5} {
		if err := st.SetBookmark(ctx, id, store.Bookmark{Favourite: true}); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := sync.Run(ctx); err != nil {
		t.Fatal(err)
	}
	dirty, _ := st.DirtyFavourites(ctx)
	if len(dirty) != 1 || dirty[0].AnimeID != 100 || !favourited(t, st, 100) {
		t.Fatalf("waiting %+v; want AniList's favourite kept and the MAL-only one settled", dirty)
	}
	refused = false
	if _, err := sync.Run(ctx); err != nil {
		t.Fatal(err)
	}
	if dirty, _ = st.DirtyFavourites(ctx); len(dirty) != 0 || !slices.Equal(up.toggles(), []int{100}) {
		t.Fatalf("waiting %+v after it could be sent, toggled %v", dirty, up.toggles())
	}
}

func TestMALStopsAtTheFirstUnreachablePush(t *testing.T) {
	up := &malServer{list: `{"data":[],"paging":{}}`, patchStatus: http.StatusServiceUnavailable}
	sync, st := newMALSync(t, up)
	ctx := t.Context()
	addAnime(t, st, 1, 11, 12)
	addAnime(t, st, 2, 12, 12)
	addAnime(t, st, 3, 13, 12)
	st.MarkWatched(ctx, 1, 1)
	st.MarkWatched(ctx, 2, 1)
	rep, _ := sync.Run(ctx)
	if rep.Failed != 1 || rep.Pushed != 0 {
		t.Fatalf("report %+v, want it to stop at the first", rep)
	}
	first := up.pushed()[0].Encode()
	for _, p := range up.pushed() {
		if p.Encode() != first {
			t.Fatal("went on to the second show")
		}
	}
	up.mu.Lock()
	up.patchStatus = 0
	up.mu.Unlock()
	if rep, err := sync.Run(ctx); err != nil || rep.Pushed != 2 {
		t.Fatalf("once back: %+v, %v", rep, err)
	}
}

func TestAPartialAnswerBuriesNothing(t *testing.T) {
	st := prefetchStore(t)
	asked := 0
	ani := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if asked++; asked > 1 {
			http.Error(w, `{"data":null,"errors":[{"message":"x","status":400}]}`, http.StatusBadRequest)
			return
		}
		io.WriteString(w, `{"data":{"Page":{"media":[{"id":5,"title":{"romaji":"Found"}}]}}}`)
	}))
	defer ani.Close()
	al := anilist.New(discard(), anilist.WithEndpoint(ani.URL), anilist.WithoutRateLimit())
	al.SetToken("tok")
	i := NewIngester(st, nil, al, discard())
	fetched, _, dead, _, err := i.fetchTitles(t.Context(), []int{5, 6})
	if err != nil || fetched != 1 || dead != 0 {
		t.Fatalf("fetched %d, buried %d, %v; an answer that was cut short must bury nothing", fetched, dead, err)
	}
	if gone, _ := st.DeadAnime(t.Context(), []int{6}); len(gone) != 0 {
		t.Fatal("a show was marked gone")
	}
}

func TestANewSeasonIsAnnouncedOnce(t *testing.T) {
	st := prefetchStore(t)
	ctx := t.Context()
	current, dropped := "CURRENT", "DROPPED"
	shows := []store.Anime{{ID: 1, Romaji: "Show"}, {ID: 2, Romaji: "Show 2"}, {ID: 3, Romaji: "Other"}, {ID: 4, Romaji: "Other 2"},
		{ID: 5, Romaji: "Quiet"}, {ID: 6, Romaji: "Quiet 2"}}
	if _, err := st.ImportList(ctx, shows, []store.Entry{
		{ID: 10, AnimeID: 1, Status: &current, UpdatedAt: 1}, {ID: 11, AnimeID: 3, Status: &dropped, UpdatedAt: 1},
		{ID: 12, AnimeID: 5, Status: &current, UpdatedAt: 1},
	}, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	st.SetAnimePref(ctx, 5, "notify.enabled", "false")
	i := NewIngester(st, nil, anilist.New(discard()), discard())
	sequel := func(id, of int) anilist.RelatedMedia {
		year, month := 2027, 4
		m := anilist.RelatedMedia{ID: id, StartDate: anilist.FuzzyDate{Year: &year, Month: &month}}
		e := anilist.RelationEdge{Type: "PREQUEL"}
		e.Node.ID, e.Node.Type = of, "ANIME"
		m.Relations.Edges = append(m.Relations.Edges, e)
		return m
	}
	for range 2 {
		i.announceSeason(ctx, sequel(2, 1))
		i.announceSeason(ctx, sequel(4, 3))
		i.announceSeason(ctx, sequel(6, 5))
	}
	got, err := st.Notifications(ctx, false, 20)
	if err != nil {
		t.Fatal(err)
	}
	var news []string
	for _, n := range got {
		if n.Kind == store.NotifySeason {
			news = append(news, n.Title+" / "+n.Body)
		}
	}
	if len(news) != 1 || !strings.Contains(news[0], "Show 2") || !strings.Contains(news[0], "Apr 2027") {
		t.Fatalf("announced %q, want the followed show's sequel once", news)
	}
}

func TestASeasonSeenWhileBrowsingIsStillAnnounced(t *testing.T) {
	st := prefetchStore(t)
	ctx := t.Context()
	current := "CURRENT"
	if _, err := st.ImportList(ctx, []store.Anime{{ID: 1, Romaji: "Show"}, {ID: 3, Romaji: "Show 3"}}, []store.Entry{
		{ID: 10, AnimeID: 1, Status: &current, UpdatedAt: 1}, {ID: 11, AnimeID: 3, Status: &current, UpdatedAt: 1},
	}, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	if err := st.MarkSource(ctx, "animeapi", 1); err != nil {
		t.Fatal(err)
	}
	down := true
	ani := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if down {
			http.Error(w, `{"data":null,"errors":[{"message":"x","status":400}]}`, http.StatusBadRequest)
			return
		}
		sequel := `{"id":%d,"relations":{"edges":[{"relationType":"PREQUEL","node":{"id":1,"type":"ANIME"}}]}}`
		fmt.Fprintf(w, `{"data":{"Page":{"media":[`+sequel+`,`+sequel+`]}}}`, 2, 3)
	}))
	defer ani.Close()
	al := anilist.New(discard(), anilist.WithEndpoint(ani.URL), anilist.WithoutRateLimit())

	soon, long := "NOT_YET_RELEASED", "FINISHED"
	name := func(s string) anilist.Title { return anilist.Title{Romaji: &s} }
	NewImporter(st, al, discard()).remember(ctx, []anilist.Media{
		{ID: 2, Title: name("Show 2"), Status: &soon}, {ID: 3, Title: name("Show 3"), Status: &soon}, {ID: 4, Title: name("Old"), Status: &long}})

	i := NewIngester(st, nil, al, discard())
	i.Relations = NewRelations(st, al, discard())
	check := func() int {
		ids, err := st.SeasonChecks(ctx)
		if err != nil {
			t.Fatal(err)
		}
		i.linkNew(ctx, ids, true)
		got, _ := st.Notifications(ctx, false, 20)
		return len(got)
	}
	if n := check(); n != 0 {
		t.Fatalf("%d announced while AniList was down", n)
	}
	if ids, _ := st.SeasonChecks(ctx); len(ids) != 2 {
		t.Fatalf("waiting = %v, want both new shows kept for the next try", ids)
	}
	down = false
	if n := check(); n != 1 {
		t.Fatalf("%d announced, want only the season that isn't on the list yet", n)
	}
	if ids, _ := st.SeasonChecks(ctx); len(ids) != 0 {
		t.Errorf("still waiting: %v", ids)
	}
}

func TestAHoldEndsWhenTheShowIsUnfollowed(t *testing.T) {
	st := prefetchStore(t)
	ctx := context.Background()
	setAiring(t, st, 5, time.Now().Add(time.Hour))
	st.SetAnimePref(ctx, 1, "autodownload.enabled", "true")
	if _, err := st.WaitSince(ctx, 1, 4); err != nil {
		t.Fatal(err)
	}
	w := watcherWith(st)
	w.dropOrphanWaits(ctx, []store.Follow{{AnimeID: 1}})
	if waits, _ := st.Waits(ctx, 0); len(waits) != 1 {
		t.Fatalf("a followed show lost its hold: %+v", waits)
	}
	w.dropOrphanWaits(ctx, []store.Follow{{AnimeID: 2}})
	if waits, _ := st.Waits(ctx, 0); len(waits) != 0 {
		t.Fatalf("the hold outlived the follow: %+v", waits)
	}
}
