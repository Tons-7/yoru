package library

import (
	"context"
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"sync/atomic"
	"testing"
	"time"

	"yoru/internal/db"
	"yoru/internal/metadata"
	"yoru/internal/player"
	"yoru/internal/store"
	"yoru/internal/transcode"
)

func TestExternalPlayersSkipOnlyWhatIsAskedFor(t *testing.T) {
	ranges := []player.SkipRange{{Kind: "op"}, {Kind: "mixed-ed"}, {Kind: "recap"}, {Kind: "ed"}, {Kind: "preview"},
		{Kind: "eyecatch"}, {Kind: "skip"}}
	kinds := func(rs []player.SkipRange) (out []string) {
		for _, r := range rs {
			out = append(out, r.Kind)
		}
		return
	}
	for _, c := range []struct {
		on   player.AutoSkip
		want string
	}{
		{player.AutoSkip{}, "[skip]"},
		{player.AutoSkip{Opening: true}, "[op skip]"},
		{player.AutoSkip{Ending: true}, "[mixed-ed ed skip]"},
		{player.AutoSkip{Recap: true, Preview: true}, "[recap preview eyecatch skip]"},
	} {
		if got := fmt.Sprint(kinds(c.on.Skipped(ranges))); got != c.want {
			t.Errorf("%+v: skipped %s, want %s", c.on, got, c.want)
		}
	}
}

func TestTheFirstAndLastSongsPlay(t *testing.T) {
	st := skipStore(t)
	ctx := context.Background()
	st.SetSetting(ctx, "playback.autoskip_op", "true")
	st.SetSetting(ctx, "playback.autoskip_ed", "true")
	p := NewPlayback(st, nil, nil, nil, t.TempDir(), slog.New(slog.DiscardHandler))
	prefs, _ := st.Prefs(ctx, 7)
	if a := p.autoSkip(ctx, PlayRequest{AnimeID: 7, Episode: 1}, prefs); a.Opening || a.Ending {
		t.Errorf("episode 1 skips its songs: %+v", a)
	}
	if a := p.autoSkip(ctx, PlayRequest{AnimeID: 7, Episode: 2}, prefs); !a.Opening || !a.Ending {
		t.Errorf("episode 2 keeps its songs: %+v", a)
	}
	st.SetSetting(ctx, "playback.skip_keep_bookends", "false")
	prefs, _ = st.Prefs(ctx, 7)
	if a := p.autoSkip(ctx, PlayRequest{AnimeID: 7, Episode: 1}, prefs); !a.Opening {
		t.Errorf("asked to skip them all, episode 1 still plays its opening: %+v", a)
	}
}

func skipStore(t *testing.T) *store.Store {
	t.Helper()
	conn, err := db.Open(filepath.Join(t.TempDir(), "test.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { conn.Close() })
	if err := conn.Migrate(); err != nil {
		t.Fatal(err)
	}
	st := store.New(conn)
	ctx := context.Background()
	if _, err := conn.W.ExecContext(ctx,
		`INSERT INTO anime (id, mal_id, title_romaji, synced_at) VALUES (7, 52991, 'Frieren', 0)`); err != nil {
		t.Fatal(err)
	}
	return st
}

type fakeProber struct{ info *transcode.MediaInfo }

func (f fakeProber) Probe(context.Context, string) (*transcode.MediaInfo, error) {
	return f.info, nil
}

func TestMpvSkipRangesPreferChaptersAndFallBack(t *testing.T) {
	st := skipStore(t)
	ctx := context.Background()
	req := PlayRequest{AnimeID: 7, Episode: 1}

	both := fakeProber{info: &transcode.MediaInfo{Duration: 1470, Chapters: []transcode.Chapter{
		{Title: "Intro", Start: 90, End: 180, Kind: "op"},
		{Title: "Credits", Start: 1350, End: 1440, Kind: "ed"},
	}}}
	p := NewPlayback(st, nil, nil, nil, t.TempDir(), slog.New(slog.DiscardHandler)).WithProber(both)

	prefs, _ := st.Prefs(ctx, 7)
	info, _ := p.probe(ctx, 7, "x.mkv")
	got, _, _ := p.skipRanges(ctx, req, info, prefs)
	if len(got) != 2 || got[0].Kind != "op" || got[0].Start != 90 || got[1].Kind != "ed" {
		t.Fatalf("chapters not used: %+v", got)
	}
	if info == nil || info.Duration <= 0 {
		t.Errorf("the probed length was lost: %+v", info)
	}

	if err := st.SaveSkips(ctx, 52991, 1, []metadata.SkipTime{
		{Kind: "ed", Start: 1300, End: 1390},
	}); err != nil {
		t.Fatal(err)
	}
	opOnly := fakeProber{info: &transcode.MediaInfo{Duration: 1470, Chapters: []transcode.Chapter{
		{Title: "Intro", Start: 90, End: 180, Kind: "op"},
	}}}
	p = NewPlayback(st, nil, nil, nil, t.TempDir(), slog.New(slog.DiscardHandler)).WithProber(opOnly)

	got, _, _ = p.skipRanges(ctx, req, opOnly.info, prefs)
	if len(got) != 2 {
		t.Fatalf("got %+v, want the chapter opening and the stored ending", got)
	}
	if !player.HasPart(got, "op") || !player.HasPart(got, "ed") {
		t.Errorf("kinds = %+v", got)
	}
	for _, r := range got {
		if r.Kind == "op" && r.Start != 90 {
			t.Errorf("the chapter opening was replaced: %+v", r)
		}
	}

	st.SaveOwnSkip(ctx, 7, 1, player.SkipRange{Kind: "op", Start: 95, End: 185, Source: "marked"})
	st.SaveOwnSkip(ctx, 7, 1, player.SkipRange{Kind: "ed", Start: 1, End: 2, Source: "found"})
	got, _, _ = p.skipRanges(ctx, req, opOnly.info, prefs)
	for _, r := range got {
		if r.Part() == "op" && r.Source != "marked" || r.Part() == "ed" && r.Source != "aniskip" {
			t.Errorf("%s came from %s", r.Kind, r.Source)
		}
	}
}

func TestPlayersGetTheRecapAndTimesOfThisFile(t *testing.T) {
	st := skipStore(t)
	ctx := context.Background()
	site := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		io.WriteString(w, `{"found":true,"results":[{"interval":{"startTime":5,"endTime":60},"skipType":"recap","skipId":"r"}]}`)
	}))
	t.Cleanup(site.Close)
	meta := metadata.New()
	meta.SetURL("aniskip", site.URL)
	if err := st.SetSetting(ctx, "playback.autoskip_recap", "true"); err != nil {
		t.Fatal(err)
	}
	prefs, _ := st.Prefs(ctx, 7)
	file := fakeProber{info: &transcode.MediaInfo{Duration: 1470, Chapters: []transcode.Chapter{
		{Title: "Intro", Start: 90, End: 180, Kind: "op"},
		{Title: "Credits", Start: 1350, End: 1440, Kind: "ed"},
	}}}
	p := NewPlayback(st, nil, nil, nil, t.TempDir(), slog.New(slog.DiscardHandler)).WithProber(file)
	p.enricher = NewEnricher(st, meta, slog.New(slog.DiscardHandler))
	if got, _, _ := p.skipRanges(ctx, PlayRequest{AnimeID: 7, Episode: 1}, file.info, prefs); !player.HasPart(got, "recap") || len(got) != 3 {
		t.Errorf("with both songs in the chapters: %+v, want the recap too", got)
	}

	p.enricher = nil
	p = p.WithProber(fakeProber{info: &transcode.MediaInfo{Duration: 1470}})
	st.SaveOwnSkip(ctx, 7, 2, player.SkipRange{Kind: "op", Start: 60, End: 150, Source: "found", Length: 1440})
	st.SaveOwnSkip(ctx, 7, 2, player.SkipRange{Kind: "ed", Start: 1300, End: 1390, Source: "marked", Length: 1440})
	got, _, _ := p.skipRanges(ctx, PlayRequest{AnimeID: 7, Episode: 2}, &transcode.MediaInfo{Duration: 1470}, prefs)
	if len(got) != 1 || got[0].Source != "marked" {
		t.Errorf("times of a file 30 seconds shorter: %+v, want only the mark", got)
	}
}

func TestSkipTimesFollowTheCutThatPlays(t *testing.T) {
	ctx := context.Background()
	tv, down := true, false
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch {
		case down:
			w.WriteHeader(http.StatusBadGateway)
		case tv:
			io.WriteString(w, `{"found":true,"results":[{"skipType":"op","skipId":"a","interval":{"startTime":10,"endTime":100}}]}`)
		default:
			w.WriteHeader(http.StatusNotFound)
		}
	}))
	t.Cleanup(srv.Close)
	st, meta := skipStore(t), metadata.New()
	meta.SetURL("aniskip", srv.URL)
	e := NewEnricher(st, meta, slog.New(slog.DiscardHandler))
	stored := func() int {
		ranges, err := st.SkipRanges(ctx, 7, 1)
		if err != nil {
			t.Fatal(err)
		}
		return len(ranges)
	}

	if err := e.Skips(ctx, 7, 1, 1420); err != nil || stored() != 1 {
		t.Fatalf("the TV cut: %v with %d times, want its opening", err, stored())
	}
	tv, down = false, true
	if err := e.Skips(ctx, 7, 1, 1500); err == nil || stored() != 1 {
		t.Fatalf("site down: %v with %d times, want the failure and the saved times kept", err, stored())
	}
	old := skipsRetryEvery
	skipsRetryEvery = -time.Second
	t.Cleanup(func() { skipsRetryEvery = old })
	e.Skips(ctx, 7, 1, 1501)
	down = false
	if err := e.Skips(ctx, 7, 1, 1501); err != nil || stored() != 0 {
		t.Fatalf("a longer cut: %v with %d times, want it asked again and the TV times gone", err, stored())
	}
}

func TestSkipsWithoutADurationDoesNotAsk(t *testing.T) {
	var calls atomic.Int32
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		calls.Add(1)
		io.WriteString(w, `{"found":false,"results":[]}`)
	}))
	t.Cleanup(srv.Close)

	meta := metadata.New()
	meta.SetURL("aniskip", srv.URL)
	e := NewEnricher(skipStore(t), meta, slog.New(slog.DiscardHandler))

	if err := e.Skips(context.Background(), 7, 1, 0); err != nil {
		t.Fatal(err)
	}
	if got := calls.Load(); got != 0 {
		t.Errorf("made %d requests with no duration, want none", got)
	}

	if err := e.Skips(context.Background(), 7, 1, 1470); err != nil {
		t.Fatal(err)
	}
	if got := calls.Load(); got != 1 {
		t.Errorf("made %d requests with a real duration, want 1", got)
	}
}
