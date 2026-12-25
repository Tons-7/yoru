package library

import (
	"context"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"testing"
	"time"

	"yoru/internal/metadata"
	"yoru/internal/store"
)

func TestAListingReadForTitlesAlsoBringsTheRecaps(t *testing.T) {
	st := openStore(t)
	ctx := context.Background()
	a := entryOf(1, "TV", "Some Show", "", "2026-10-04", 12, 24)
	malID, status := 77, "RELEASING"
	a.MalID, a.Status = &malID, &status
	if _, err := st.ImportList(ctx, []store.Anime{a}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	if _, err := st.SaveEpisodes(ctx, 1, []metadata.Episode{{Number: 1, AirDate: time.Now().Add(-24 * time.Hour).Unix()}}); err != nil {
		t.Fatal(err)
	}
	if err := st.MarkFlagsFetched(ctx, malID, false); err != nil {
		t.Fatal(err)
	}
	asked := 0
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		asked++
		io.WriteString(w, `{"data":[{"mal_id":1,"title":"The Story So Far","recap":true}],"pagination":{"has_next_page":false}}`)
	}))
	t.Cleanup(srv.Close)
	meta := metadata.New()
	meta.SetURL("tenrai", srv.URL)
	e := NewEnricher(st, meta, slog.New(slog.DiscardHandler))

	crawl := e.crawl(ctx, 1, malID)
	e.flags(ctx, 1, malID, crawl)
	if asked != 0 {
		t.Fatal("flags read a moment ago were asked for again")
	}
	e.englishTitles(ctx, 1, crawl)
	eps, err := st.Episodes(ctx, 1)
	if err != nil || len(eps) == 0 || !eps[0].Recap || asked != 1 {
		t.Errorf("episodes %+v, %v after %d requests; want episode 1 marked as a recap after one", eps, err, asked)
	}
}
