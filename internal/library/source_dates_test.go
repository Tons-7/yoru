package library

import (
	"fmt"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"testing"
	"time"

	"yoru/internal/corpus"
	"yoru/internal/metadata"
	"yoru/internal/score"
)

func TestSourcesKeepTheDateOfTheirNewestData(t *testing.T) {
	filler := time.Date(2026, 4, 18, 9, 30, 0, 0, time.UTC)
	group, asked := "One", map[string]int{}
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		asked[r.URL.Path]++
		switch r.URL.Path {
		case "/filler":
			w.Header().Set("Last-Modified", filler.Format(http.TimeFormat))
			fmt.Fprint(w, `[{"slug":"a","mappings":{"mal_id":5},"episodes":[{"episode":1,"type":"filler"}]}]`)
		case "/seadex":
			fmt.Fprint(w, `{"page":1,"totalPages":1,"items":[`+
				`{"alID":1,"updated":"2026-03-02 10:00:00.123Z","expand":{"trs":[{"releaseGroup":"A"}]}},`+
				`{"alID":2,"updated":"2026-01-02 10:00:00.123Z","expand":{"trs":[{"releaseGroup":"B"}]}}]}`)
		case "/animeapi":
			w.Header().Set("ETag", `"`+group+`"`)
			fmt.Fprint(w, "anilist\tmyanimelist\n")
		default:
			fmt.Fprintf(w, `{"specifications":[{"name":%q,"implementation":"ReleaseTitleSpecification","fields":{"value":%q}}]}`, group, group)
		}
	}))
	t.Cleanup(srv.Close)
	t.Cleanup(func() { score.SetGroupTiers(nil) })

	st, ctx := openStore(t), t.Context()
	meta := metadata.New()
	meta.SetURL("filler", srv.URL+"/filler")
	meta.SetURL("seadex", srv.URL+"/seadex")
	meta.SetURL("trash", srv.URL+"/trash/")
	e := NewEnricher(st, meta, slog.New(slog.DiscardHandler))
	f := corpus.NewFetcher()
	f.SetURL("animeapi", srv.URL+"/animeapi")
	ing := NewIngester(st, f, nil, slog.New(slog.DiscardHandler))
	readAll := func(force bool) map[string]int64 {
		t.Helper()
		_, a := e.Fillers(ctx, force)
		_, b := e.SeaDex(ctx, force)
		_, c := e.GroupTiers(ctx, force)
		_, _, d := ing.discover(ctx)
		for _, err := range []error{a, b, c, d, ing.mark(ctx, "animeapi", 0)} {
			if err != nil {
				t.Fatal(err)
			}
		}
		dates, err := st.SourceDates(ctx)
		if err != nil {
			t.Fatal(err)
		}
		return dates
	}

	if err := st.MarkSource(ctx, "filler", 1); err != nil {
		t.Fatal(err)
	}
	for _, force := range []bool{false, true} {
		dates := readAll(force)
		if len(dates) != 2 || dates["filler"] != filler.Unix() || dates["seadex"] != time.Date(2026, 3, 2, 10, 0, 0, 0, time.UTC).Unix() {
			t.Fatalf("dates %v, want the filler list's and SeaDex's own, and none for lists that carry no date", dates)
		}
	}
	readAll(false)
	if asked["/filler"] != 2 || asked["/seadex"] != 2 {
		t.Errorf("asked %v, want a list just read to be left alone", asked)
	}

	group = "Two"
	if dates := readAll(true); time.Now().Unix()-dates["trash"] > 60 || time.Now().Unix()-dates["animeapi"] > 60 {
		t.Errorf("dates %v, want today for the lists that changed", dates)
	}
}
