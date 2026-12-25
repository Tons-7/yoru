package library

import (
	"context"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"sync/atomic"
	"testing"
	"time"

	"yoru/internal/anilist"
	"yoru/internal/metadata"
	"yoru/internal/store"
)

func TestSavedEpisodesDoNotWaitForASlowSite(t *testing.T) {
	st, conn, _ := catalogueStore(t, &fakeCatalogue{})
	ctx := context.Background()
	status := "RELEASING"
	if _, err := st.ImportList(ctx, []store.Anime{{ID: 3, Romaji: "Show", Status: &status}}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	if _, err := st.SaveEpisodes(ctx, 3, []metadata.Episode{{Number: 1}}); err != nil {
		t.Fatal(err)
	}
	if err := st.MarkEpisodesFetched(ctx, 3, 1); err != nil {
		t.Fatal(err)
	}
	old := func() {
		if _, err := conn.W.Exec(`UPDATE corpus_source SET refreshed_at = refreshed_at - 86400`); err != nil {
			t.Fatal(err)
		}
	}
	old()

	var asked atomic.Int32
	var broken atomic.Bool
	hold := make(chan struct{})
	site := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		asked.Add(1)
		if broken.Load() {
			w.WriteHeader(http.StatusBadGateway)
			return
		}
		<-hold
		io.WriteString(w, `{"episodes":{"1":{"episodeNumber":1},"2":{"episodeNumber":2}}}`)
	}))
	t.Cleanup(site.Close)
	meta := metadata.New()
	meta.SetURL("anizip", site.URL)
	e := NewEnricher(st, meta, discard())

	start := time.Now()
	if !e.Episodes(ctx, 3) || !e.Episodes(ctx, 3) {
		t.Fatal("the list being looked up is not said")
	}
	if took := time.Since(start); took > 3500*time.Millisecond || asked.Load() != 1 {
		t.Errorf("two openings took %v and asked %d times, want about a second each and one lookup", took, asked.Load())
	}
	close(hold)
	eventually(t, "the new episode to be saved", func() bool {
		eps, err := st.Episodes(ctx, 3)
		return err == nil && len(eps) == 2
	})
	eventually(t, "the lookup to be over", func() bool { return !e.Episodes(ctx, 3) })

	old()
	broken.Store(true)
	for range 3 {
		if e.Episodes(ctx, 3) {
			t.Error("a failed lookup is still said to be running")
		}
	}
	if asked.Load() != 2 {
		t.Errorf("asked %d times, want one try and no more for ten minutes", asked.Load()-1)
	}
	if !st.EpisodesStale(ctx, 3, episodeRefresh) {
		t.Error("the failed lookup counts as a fresh list")
	}
}

func TestALaterSeasonDoesNotTakeTheFirstSeriesFillers(t *testing.T) {
	st, _, _ := catalogueStore(t, &fakeCatalogue{})
	ctx := context.Background()
	one, two := 918, 28977
	many, few := 4, 2
	if _, err := st.ImportList(ctx, []store.Anime{
		{ID: 1, Romaji: "Gintama", MalID: &one, Episodes: &many},
		{ID: 2, Romaji: "Gintama°", MalID: &two, Episodes: &few},
	}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	for id, n := range map[int]int{1: many, 2: few} {
		var eps []metadata.Episode
		for i := range n {
			eps = append(eps, metadata.Episode{Number: i + 1})
		}
		if _, err := st.SaveEpisodes(ctx, id, eps); err != nil {
			t.Fatal(err)
		}
	}
	site := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/shows" {
			io.WriteString(w, `<a href="/shows/gintama">Gintama</a>`)
			return
		}
		for n := 1; n <= 6; n++ {
			fmt.Fprintf(w, `<tr class="filler" id="eps-%d">`, n)
		}
	}))
	t.Cleanup(site.Close)
	meta := metadata.New()
	meta.SetURL("fillersite", site.URL+"/shows")
	meta.SetURL("fillershow", site.URL+"/show")
	e := NewEnricher(st, meta, discard())
	fillers := func(id int) (n int) {
		eps, err := st.Episodes(ctx, id)
		if err != nil {
			t.Fatal(err)
		}
		for _, ep := range eps {
			if ep.Filler == "filler" {
				n++
			}
		}
		return n
	}

	e.fillerGaps(ctx, 2, two)
	if fillers(2) != 0 {
		t.Fatal("marked before its seasons are known")
	}
	if err := st.SaveRelations(ctx, []int{1}, []store.Relation{{AnimeID: 1, RelatedID: 2, Kind: "SEQUEL"}}); err != nil {
		t.Fatal(err)
	}
	if _, err := st.RebuildFranchisesFor(ctx, []int{1, 2}, map[int]string{1: "2006-04-04", 2: "2015-04-08"}); err != nil {
		t.Fatal(err)
	}
	if err := st.MarkRelationsFetched(ctx, []int{1, 2}); err != nil {
		t.Fatal(err)
	}
	e.fillerGaps(ctx, 1, one)
	e.fillerGaps(ctx, 2, two)
	if fillers(1) != many || fillers(2) != 0 {
		t.Errorf("first series %d fillers, third season %d; want %d and none", fillers(1), fillers(2), many)
	}
}

func TestAShowDueTodayIsCheckedLikeAnAiringOne(t *testing.T) {
	st, conn, al := catalogueStore(t, &fakeCatalogue{status: map[int]string{5: "NOT_YET_RELEASED"}})
	ctx := context.Background()
	imp := NewImporter(st, al, discard())
	if _, err := imp.Hydrate(ctx, []int{5}); err != nil {
		t.Fatal(err)
	}
	starts := func(at time.Time) bool {
		t.Helper()
		if _, err := conn.W.Exec(`UPDATE anime SET synced_at = unixepoch() - 3600,
			media = json_set(media, '$.startDate', json_object('year', ?, 'month', ?, 'day', ?)) WHERE id = 5`,
			at.Year(), int(at.Month()), at.Day()); err != nil {
			t.Fatal(err)
		}
		_, _, fresh, ok := imp.Kept(ctx, 5)
		if !ok {
			t.Fatal("the show was not kept")
		}
		return fresh
	}
	tokyo := time.Now().In(time.FixedZone("JST", 9*3600))
	if starts(tokyo) {
		t.Error("a film out today in Japan counts as fresh an hour after it was fetched")
	}
	if !starts(tokyo.AddDate(0, 0, 2)) {
		t.Error("a film out in two days is asked for again after an hour")
	}
	year, month := 2020, 1
	if begun(anilist.FuzzyDate{Year: &year, Month: &month}, time.Now()) {
		t.Error("a start without a day counts as begun")
	}
}
