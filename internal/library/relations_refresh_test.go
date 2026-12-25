package library

import (
	"io"
	"net/http"
	"net/http/httptest"
	"sync/atomic"
	"testing"
	"time"

	"yoru/internal/anilist"
	"yoru/internal/store"
)

func TestALongShowIsWalkedToItsLastSeason(t *testing.T) {
	var asked atomic.Int32
	answers := map[int]string{}
	var shows []store.Anime
	for id := 1; id <= 8; id++ {
		shows = append(shows, tvEntry(id, "2020-01-0"+itoa(id)))
		var edges []string
		if id > 1 {
			edges = append(edges, edge("PREQUEL", id-1, "TV"))
		}
		if id < 8 {
			edges = append(edges, edge("SEQUEL", id+1, "TV"))
		}
		answers[id] = media(id, edges...)
	}
	st := prefetchStore(t)
	if _, err := st.ImportList(t.Context(), shows, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	r := NewRelations(st, relationsServer(t, answers, &asked), discard())
	if err := r.Ensure(t.Context(), 1); err != nil {
		t.Fatal(err)
	}
	if fr, _ := st.Franchise(t.Context(), 1); len(fr.Seasons) != 8 {
		t.Fatalf("%d seasons, want all 8", len(fr.Seasons))
	}
}

func TestALinkTheSiteTookAwayIsForgotten(t *testing.T) {
	var asked atomic.Int32
	st := prefetchStore(t)
	ctx := t.Context()
	if _, err := st.ImportList(ctx, []store.Anime{tvEntry(1, "2020-01-01"), tvEntry(2, "2021-01-01")}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	r := NewRelations(st, relationsServer(t, map[int]string{
		1: media(1, edge("SEQUEL", 2, "TV")), 2: media(2, edge("PREQUEL", 1, "TV")),
	}, &asked), discard())
	if err := r.Ensure(ctx, 1); err != nil {
		t.Fatal(err)
	}
	r.al = relationsServer(t, map[int]string{1: media(1), 2: media(2)}, &asked)
	if _, err := r.Fetch(ctx, 1); err != nil {
		t.Fatal(err)
	}
	for _, id := range []int{1, 2} {
		if fr, _ := st.Franchise(ctx, id); len(fr.Seasons) > 1 {
			t.Fatalf("show %d still has %d seasons", id, len(fr.Seasons))
		}
	}
	if known, _ := st.HasRelations(ctx, 1); !known {
		t.Fatal("the show no longer counts as looked up")
	}
}

func TestASearchDoesNotWaitForAWeeklyRefresh(t *testing.T) {
	var asked atomic.Int32
	st, conn := storeWithDB(t)
	ctx := t.Context()
	if _, err := st.ImportList(ctx, []store.Anime{tvEntry(1, "2020-01-01"), tvEntry(2, "2021-01-01")}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	r := NewRelations(st, relationsServer(t, map[int]string{
		1: media(1, edge("SEQUEL", 2, "TV")), 2: media(2, edge("PREQUEL", 1, "TV")),
	}, &asked), discard())
	if err := r.Ensure(ctx, 1); err != nil {
		t.Fatal(err)
	}
	runSQL(t, conn, `UPDATE relation_fetch SET fetched_at = unixepoch() - 30*24*3600`)

	hold := make(chan struct{})
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		<-hold
		io.WriteString(w, `{"data":{"Page":{"media":[`+media(1, edge("SEQUEL", 2, "TV"))+`,`+media(2, edge("PREQUEL", 1, "TV"))+`]}}}`)
	}))
	t.Cleanup(srv.Close)
	r.al = anilist.New(discard(), anilist.WithEndpoint(srv.URL), anilist.WithoutRateLimit())
	done := make(chan error, 1)
	go func() { done <- r.Ensure(ctx, 1) }()
	select {
	case err := <-done:
		if err != nil {
			t.Error(err)
		}
	case <-time.After(5 * time.Second):
		t.Error("a show Yoru already knows waited for AniList")
	}
	close(hold)
	eventually(t, "the refresh behind it", func() bool { return !st.RelationsStale(ctx, 1, relationsMaxAge) })
	r.lookup <- struct{}{}
}
