package library

import (
	"context"
	"encoding/json"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"sync"
	"testing"

	"yoru/internal/metadata"
	"yoru/internal/player"
)

func TestSkipTimesAreSharedOnceAndOnlyWhenOn(t *testing.T) {
	var mu sync.Mutex
	var got []map[string]any
	var paths []string
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		var body map[string]any
		json.NewDecoder(r.Body).Decode(&body)
		mu.Lock()
		got, paths = append(got, body), append(paths, r.URL.Path)
		mu.Unlock()
		w.Write([]byte(`{"message":"ok"}`))
	}))
	t.Cleanup(srv.Close)
	meta := metadata.New()
	meta.SetURL("aniskip-base", srv.URL+"/v2/skip-times")
	st := skipStore(t)
	e := NewEnricher(st, meta, slog.New(slog.DiscardHandler))
	ctx := context.Background()
	op := player.SkipRange{Kind: "op", Start: 87, End: 176.9, Source: "chapters"}

	if err := e.ShareSkip(ctx, 7, 3, op, 1420); err == nil || len(got) != 0 {
		t.Fatalf("shared with sharing off: %v, %v", err, got)
	}
	st.SetSetting(ctx, "skips.share", "true")
	for range 2 {
		if err := e.ShareSkip(ctx, 7, 3, op, 1420); err != nil {
			t.Fatal(err)
		}
	}
	for range 2 {
		if err := e.VoteSkip(ctx, "a1b2", false); err != nil {
			t.Fatal(err)
		}
	}
	if len(got) != 2 {
		t.Fatalf("sent %d, want one submission and one vote: %v", len(got), paths)
	}
	sub := got[0]
	if paths[0] != "/v2/skip-times/52991/3" || sub["skipType"] != "op" || sub["startTime"] != 87.0 ||
		sub["episodeLength"] != 1420.0 || sub["providerName"] != "Yoru" || len(sub["submitterId"].(string)) != 36 {
		t.Errorf("submission %s %v", paths[0], sub)
	}
	if paths[1] != "/v2/skip-times/vote/a1b2" || got[1]["voteType"] != "downvote" {
		t.Errorf("vote %s %v", paths[1], got[1])
	}
	if id, _ := st.Setting(ctx, "skips.submitter"); id != sub["submitterId"] {
		t.Errorf("submitter %q, sent %v", id, sub["submitterId"])
	}

	mark := player.SkipRange{Kind: "ed", Start: 1300, End: 1420.35, Source: "marked"}
	for _, start := range []float64{1300, 1300.2, 1310} {
		mark.Start = start
		if err := e.ShareSkip(ctx, 7, 3, mark, 1420); err != nil {
			t.Fatal(err)
		}
	}
	if len(got) != 4 || got[2]["startTime"] != 1300.0 || got[3]["startTime"] != 1310.0 {
		t.Fatalf("sent %v, want the first mark and then the corrected one", got[2:])
	}
	if got[2]["endTime"] != 1420.0 {
		t.Errorf("an ending past the end of the episode was sent as %v", got[2]["endTime"])
	}
	again := op
	again.Start = 90
	if err := e.ShareSkip(ctx, 7, 3, again, 1420); err != nil || len(got) != 4 {
		t.Errorf("another release's chapters were sent too: %v, %v", err, got[4:])
	}
}
