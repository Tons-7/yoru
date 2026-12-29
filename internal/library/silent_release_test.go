package library

import (
	"errors"
	"net/http"
	"testing"
	"testing/synctest"
	"time"

	"yoru/internal/indexer"
	"yoru/internal/parse"
	"yoru/internal/score"
	"yoru/internal/torrent"
)

func TestASilentReleaseFoundAheadIsTriedAgainLater(t *testing.T) {
	old := prefetchWarmCap
	prefetchWarmCap = 200 * time.Millisecond
	t.Cleanup(func() { prefetchWarmCap = old })
	const holds, lacks = "[Silent] Sousou no Frieren - 01 [1080p].mkv", "[Other] Sousou no Frieren (01-12) [1080p]"
	engine := newFakeEngine()
	engine.stuck[otherHash] = true
	engine.packs = map[string][]torrent.File{goodHash: {
		{Name: "Pack/Sousou no Frieren - 02.mkv", Length: 1 << 30}, {Name: "Pack/Sousou no Frieren - 03.mkv", Length: 1 << 30},
	}}
	p := withFetcher(newPlayback(t, engine, []indexer.Torrent{release(goodHash, lacks, 50)}))
	p.prefetch.storePrepared(1, 1, score.Rank([]score.Candidate{
		{Torrent: release(otherHash, holds, 900), Release: parse.Parse(holds), Confirmed: true},
	}, score.DefaultPreferences())...)

	_, _, err := p.prefetch.fetch(t.Context(), 1, 1, 1, score.DefaultPreferences(), true)
	if !errors.Is(err, ErrSeedersSilent) || !swarmFailure(err) {
		t.Fatalf("download said %v, want the silent release so that it is tried again", err)
	}
}

func TestASilentPackOfASpecialIsTriedAgainLater(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		engine := newFakeEngine()
		engine.packs = map[string][]torrent.File{goodHash: seasonFiles()}
		answers := inProcess(engine.handler())
		asked := 0
		client := torrent.NewClient("http://engine.test").WithTransport(roundTrip(func(r *http.Request) (*http.Response, error) {
			if r.URL.Query().Get("list_only") == "true" {
				if asked++; asked == 1 {
					<-r.Context().Done()
					return nil, r.Context().Err()
				}
			}
			return answers.RoundTrip(r)
		}))
		st := harborStore(t)
		finder := NewFinder(st, fixedIndexer{results: []indexer.Torrent{
			sized(goodHash, harborPack, 90, 9), sized(goodHash[:39]+"3", harborPack, 40, 9),
		}}, discard())
		engine.packs[goodHash[:39]+"3"] = seasonFiles()

		_, _, err := NewPrefetcher(st, finder, client, discard()).fetch(t.Context(), harborSpecial, 1, 0, score.DefaultPreferences(), true)
		if !errors.Is(err, torrent.ErrNoFileList) || asked != 2 {
			t.Fatalf("asked %d packs and said %v, want the silent one so that it is tried again", asked, err)
		}
	})
}
