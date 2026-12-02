package indexer

import (
	"context"
	"net/http"
	"net/url"
	"strings"
	"testing"
	"time"
)

type fixedSource struct {
	name string
	out  []Torrent
}

func (f fixedSource) Name() string                                     { return f.name }
func (f fixedSource) Search(context.Context, Query) ([]Torrent, error) { return f.out, nil }

func TestARepeatedReleaseKeepsEverySitesTrackers(t *testing.T) {
	tosho := []string{"http://tosho.example/announce"}
	m := Multi{Sources: []Source{
		fixedSource{"tokyotosho", []Torrent{{InfoHash: "AA", Title: "x", Indexer: "tokyotosho", Trackers: tosho}}},
		fixedSource{"nyaa", []Torrent{{InfoHash: "aa", Title: "x", Indexer: "nyaa", Seeders: 9, SeedersKnown: true,
			Trackers: []string{"http://extra.example/announce", tosho[0]}}}},
	}}
	got, err := m.Search(t.Context(), Query{Text: "x"})
	if err != nil || len(got) != 1 {
		t.Fatalf("%+v, %v; want one release", got, err)
	}
	magnet, _ := url.QueryUnescape(got[0].Magnet())
	for _, want := range []string{tosho[0], nyaaTracker, "http://extra.example/announce"} {
		if strings.Count(magnet, want) != 1 {
			t.Errorf("%s is in the magnet %d times", want, strings.Count(magnet, want))
		}
	}
	if strings.Index(magnet, nyaaTracker) > strings.Index(magnet, trackers[0]) {
		t.Error("the site's own tracker is asked after the public ones")
	}
	if got[0].Seeders != 9 {
		t.Errorf("%d seeders, want the counted number", got[0].Seeders)
	}
	if len(tosho) != 1 {
		t.Error("the first site's own list was written to")
	}
}

func TestTheSameSiteTwiceIsSearchedOnce(t *testing.T) {
	s := NewSites()
	site := Site{Type: "nyaa", URL: "https://nyaa.example"}
	if errs := s.Set([]Site{site, site}); len(errs) != 0 {
		t.Fatal(errs)
	}
	if general, adult := s.Counts(); general != 1 || adult != 0 {
		t.Fatalf("%d general, %d adult; want one", general, adult)
	}
}

func TestSukebeiAsksForAnimeUnderItsOwnName(t *testing.T) {
	var asked url.Values
	base := testNyaa(t, func(w http.ResponseWriter, r *http.Request) {
		asked = r.URL.Query()
		w.Write([]byte(strings.ReplaceAll(listingHTML, "c=1_2", "c=1_1")))
	}).base
	s := NewSukebei(base, WithNyaaDelay(time.Nanosecond))
	got, err := s.Search(t.Context(), Query{Text: "show"})
	if err != nil || len(got) == 0 {
		t.Fatalf("%+v, %v", got, err)
	}
	if s.Name() != "sukebei" || asked.Get("c") != CategorySukebeiAnime || got[0].Indexer != "sukebei" {
		t.Errorf("named %q, category %q, results from %q", s.Name(), asked.Get("c"), got[0].Indexer)
	}
}
