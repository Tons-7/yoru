package library

import (
	"context"
	"errors"
	"slices"
	"strings"
	"testing"
	"testing/synctest"
	"time"

	"yoru/internal/indexer"
	"yoru/internal/score"
	"yoru/internal/store"
)

func TestASeasonPackFromBeforeTheEpisodeAiredIsNotTheEpisode(t *testing.T) {
	ctx := context.Background()
	aired := time.Now().Add(-time.Hour)
	published := func(hash, title string, at time.Time) indexer.Torrent {
		r := release(hash, title, 500)
		r.Published = at
		return r
	}
	old := published(goodHash, "[Best] Show S01 [1080p]", aired.Add(-90*24*time.Hour))
	for name, c := range map[string]struct {
		releases []indexer.Torrent
		want     string
	}{
		"old pack alone":          {[]indexer.Torrent{old}, ""},
		"old pack and the single": {[]indexer.Torrent{old, published(deadHash, "[Best] Show - 04 [1080p].mkv", aired.Add(time.Minute))}, deadHash},
		"pack made since":         {[]indexer.Torrent{published(goodHash, "[Best] Show S01 [1080p]", aired.Add(time.Minute))}, goodHash},
		"pack naming the episode": {[]indexer.Torrent{published(goodHash, "[Best] Show (01-04) [1080p]", aired.Add(-time.Hour))}, goodHash},
		"pack of unknown age":     {[]indexer.Torrent{published(goodHash, "[Best] Show S01 [1080p]", time.Time{})}, goodHash},
	} {
		st := prefetchStore(t)
		setAiring(t, st, 4, aired)
		w := watcherWith(st, c.releases...)
		rep, err := w.Poll(ctx)
		if err != nil {
			t.Fatal(err)
		}
		if got := len(notifications(t, st)); got != rep.Notified || (got == 1) != (c.want != "") {
			t.Errorf("%s: %d alerts, want one: %v", name, got, c.want != "")
		}
		ranked, err := w.find(ctx, 1, 4, score.DefaultPreferences(), nil)
		if err != nil {
			t.Fatal(err)
		}
		best := ""
		if r := firstConfirmed(ranked); r != nil {
			best = r.Torrent.InfoHash
		}
		if best != c.want {
			t.Errorf("%s: took %q, want %q", name, best, c.want)
		}
	}
}

func TestAStandaloneFilmIsRecognised(t *testing.T) {
	st := linkedStore(t, []store.Anime{entryOf(1, "MOVIE", "Suzume no Tojimari", "Suzume", "2022-11-11", 1, 121)})
	got := findIn(t, st, 1, 1, release(goodHash, "[Group] Suzume no Tojimari (2022) [1080p WEB-DL]", 50))
	if len(got.Results) != 1 || !got.Results[0].Confirmed {
		t.Errorf("the film's own release is not confirmed: %+v", got.Results)
	}
}

type stuckSource struct{}

func (stuckSource) Name() string { return "stuck" }
func (stuckSource) Search(ctx context.Context, _ indexer.Query) ([]indexer.Torrent, error) {
	time.Sleep(time.Minute)
	return nil, ctx.Err()
}

func TestSearchesStillInLineStopWhenNobodyWaits(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		ctx, cancel := context.WithTimeout(t.Context(), time.Second)
		defer cancel()
		start := time.Now()
		batches := (&Finder{log: discard()}).searchAll(ctx, stuckSource{}, strings.Fields(strings.Repeat("show ", 40)), searchConcurrency)
		if took := time.Since(start); took > time.Minute {
			t.Errorf("waited %v for searches nobody wants", took)
		}
		if !slices.ContainsFunc(batches, func(b searchBatch) bool { return errors.Is(b.err, context.DeadlineExceeded) }) {
			t.Error("the searches left in line read as answered")
		}
	})
}
