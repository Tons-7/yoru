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

	"yoru/internal/metadata"
	"yoru/internal/store"
)

func TestAMyAnimeListShowIsAskedForOnceAndKeptWhileItsSiteIsDown(t *testing.T) {
	var asked atomic.Int32
	var down atomic.Bool
	site := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		asked.Add(1)
		if down.Load() {
			http.Error(w, "busy", http.StatusBadGateway)
			return
		}
		io.WriteString(w, `{"data":{"mal_id":901,"title":"Only There"}}`)
	}))
	t.Cleanup(site.Close)
	meta := metadata.New()
	meta.SetURL("tenrai-anime", site.URL)
	e := NewEnricher(openStore(t), meta, discard())
	for range 2 {
		if d, err := e.Anime(t.Context(), 901); err != nil || d.Romaji != "Only There" {
			t.Fatalf("detail = %+v, err %v", d, err)
		}
	}
	if asked.Load() != 1 {
		t.Fatalf("asked %d times for one show", asked.Load())
	}
	kept := e.shows[901]
	kept.at = time.Now().Add(-2 * showTTL)
	e.shows[901] = kept
	down.Store(true)
	wait, cancel := context.WithTimeout(t.Context(), 200*time.Millisecond)
	defer cancel()
	if d, err := e.Anime(wait, 901); err != nil || d.Romaji != "Only There" {
		t.Fatalf("detail = %+v, err %v, want the one loaded before", d, err)
	}
	if asked.Load() < 2 {
		t.Fatal("an old copy was not checked again")
	}
}

func TestListingNamesAShowOnlyMyAnimeListHas(t *testing.T) {
	for _, c := range []struct{ count, named, asks int }{{2, 2, 1}, {3, 0, 1}, {0, 0, 0}} {
		e, st, asked := listed(t, "RELEASING", 2)
		a := store.Anime{ID: -88, Romaji: "Only There", Synonyms: "[]", Genres: "[]"}
		if c.count > 0 {
			a.Episodes = &c.count
		}
		if _, err := st.ImportList(t.Context(), []store.Anime{a}, nil, store.ImportMerge); err != nil {
			t.Fatal(err)
		}
		e.listing(t.Context(), -88, 88)
		eps, err := st.Episodes(t.Context(), -88)
		if err != nil {
			t.Fatal(err)
		}
		var dated int
		for _, ep := range eps {
			if ep.AirDate != nil || ep.TitleEN != nil {
				dated++
			}
		}
		if (dated > 0) != (c.named > 0) || int(asked.Load()) != c.asks {
			t.Errorf("%d known episodes: %d described, asked %d times", c.count, dated, asked.Load())
		}
	}
}

func TestEpisodeTitlesAreAskedForAgainSoonAfterAFailure(t *testing.T) {
	st := openStore(t)
	ctx := t.Context()
	malID, status := 61578, "FINISHED"
	a := entryOf(1, "TV", "Old Show", "", "2020-01-01", 1, 24)
	a.MalID, a.Status = &malID, &status
	if _, err := st.ImportList(ctx, []store.Anime{a}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	aired := time.Date(2020, 1, 1, 0, 0, 0, 0, time.UTC).Unix()
	if _, err := st.SaveEpisodes(ctx, 1, []metadata.Episode{{Number: 1, TitleJA: "一", AirDate: aired}}); err != nil {
		t.Fatal(err)
	}
	e := NewEnricher(st, metadata.New(), discard())
	e.fetching[malID] = struct{}{}
	var asked int
	down := true
	crawl := func() (metadata.Listing, error) {
		if asked++; down {
			return metadata.Listing{}, fmt.Errorf("busy")
		}
		return metadata.Listing{Episodes: []metadata.Episode{{Number: 1, TitleEN: "One", AirDate: aired}}}, nil
	}
	e.englishTitles(ctx, 1, crawl)
	e.englishTitles(ctx, 1, crawl)
	if asked != 1 || e.TitlesPending(ctx, 1) {
		t.Fatalf("asked %d times, pending %v; want one try and no polling while the site is down", asked, e.TitlesPending(ctx, 1))
	}
	down = false
	e.siteFailed[titlesFailed(1)] = time.Now().Add(-episodesRetry)
	e.englishTitles(ctx, 1, crawl)
	eps, err := st.Episodes(ctx, 1)
	if err != nil || len(eps) != 1 || eps[0].TitleEN == nil || *eps[0].TitleEN != "One" {
		t.Fatalf("episodes = %+v, err %v, want the title ten minutes later", eps, err)
	}
}

func TestTheFillerSiteIsAskedAgainSoonAfterAFailure(t *testing.T) {
	st := openStore(t)
	ctx := t.Context()
	malID, count := 918, 2
	if _, err := st.ImportList(ctx, []store.Anime{{ID: 1, Romaji: "Gintama", MalID: &malID, Episodes: &count}}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	if _, err := st.SaveEpisodes(ctx, 1, []metadata.Episode{{Number: 1}, {Number: 2}}); err != nil {
		t.Fatal(err)
	}
	if err := st.MarkRelationsFetched(ctx, []int{1}); err != nil {
		t.Fatal(err)
	}
	const key = "fillersite:918"
	answer := ""
	site := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch {
		case r.URL.Path == "/shows":
			io.WriteString(w, `<a href="/shows/gintama">Gintama</a>`)
		case answer == "":
			http.Error(w, "busy", http.StatusBadGateway)
		default:
			io.WriteString(w, answer)
		}
	}))
	t.Cleanup(site.Close)
	meta := metadata.New()
	meta.SetURL("fillersite", site.URL+"/shows")
	meta.SetURL("fillershow", site.URL+"/show")
	e := NewEnricher(st, meta, discard())
	marked := func() bool {
		at, err := st.SourceRefreshedAt(ctx, key)
		return err == nil && !at.IsZero()
	}

	e.fillerGaps(ctx, 1, malID)
	if marked() || !e.justFailed(key) {
		t.Fatal("a failed site was noted as looked up for a day")
	}
	answer = `<p>a page without episodes</p>`
	delete(e.siteFailed, key)
	e.fillerGaps(ctx, 1, malID)
	if !marked() {
		t.Fatal("a page that answered without episodes is asked for again and again")
	}
}
