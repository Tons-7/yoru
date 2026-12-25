package server

import (
	"io"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

	"yoru/internal/config"
	"yoru/internal/jimaku"
	"yoru/internal/library"
	"yoru/internal/metadata"
	"yoru/internal/store"
)

func TestAFailedLookupIsSaidInPlainWords(t *testing.T) {
	site := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.WriteHeader(http.StatusServiceUnavailable)
	}))
	t.Cleanup(site.Close)
	meta := metadata.New()
	for _, name := range []string{"characters", "tenrai-full", "tenrai-staff", "tenrai-person", "tenrai-character"} {
		meta.SetURL(name, site.URL)
	}
	h := newHarness(t, config.Config{}, nil, func(d *Deps) { d.Enricher = library.NewEnricher(d.Store, meta, quiet) })
	mal := 50
	if _, err := h.store.ImportList(t.Context(), []store.Anime{{ID: 1, Romaji: "Show", MalID: &mal}}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	for _, path := range []string{"/api/anime/1/characters", "/api/anime/1/extra", "/api/person/5", "/api/character/5"} {
		code, out := h.call(t, "GET", path, "")
		said, _ := out["error"].(string)
		if code != http.StatusBadGateway || !strings.HasSuffix(said, "couldn't be loaded. Try again.") {
			t.Errorf("%s: %d %v, want a failure in plain words", path, code, out)
		}
	}

	full := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) { io.WriteString(w, `{"data":{"mal_id":50}}`) }))
	t.Cleanup(full.Close)
	meta.SetURL("tenrai-full", full.URL)
	if code, out := h.call(t, "GET", "/api/anime/1/extra", ""); code != http.StatusOK || out["staffMissing"] != true {
		t.Errorf("only the staff failed: %d %v, want it said", code, out)
	}
}

func TestAniListDownIsSaidInPlainWords(t *testing.T) {
	h := newHarness(t, config.Config{}, func(w http.ResponseWriter, r *http.Request) {
		io.WriteString(w, `{"errors":[{"message":"Internal Server Error","status":500}]}`)
	})
	code, out := h.call(t, "GET", "/api/random?genres=Action", "")
	if code != http.StatusServiceUnavailable || out["anilistDown"] != true || out["error"] != "Couldn't reach AniList. Try again in a minute." {
		t.Errorf("%d %v", code, out)
	}
}

func TestSeasonsThatCouldNotBeLookedUpAreAFailure(t *testing.T) {
	h := newHarness(t, config.Config{}, func(w http.ResponseWriter, r *http.Request) {
		io.WriteString(w, `{"errors":[{"message":"Internal Server Error","status":500}]}`)
	}, func(d *Deps) { d.Relations = library.NewRelations(d.Store, d.AniList, quiet) })
	ctx := t.Context()
	english := "Show Two"
	if _, err := h.store.ImportList(ctx, []store.Anime{{ID: 1, Romaji: "Bangumi"}, {ID: 2, Romaji: "Bangumi 2", English: &english}},
		nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	if code, out := h.call(t, "GET", "/api/franchise?id=1", ""); code != http.StatusServiceUnavailable || out["error"] == nil {
		t.Fatalf("never looked up: %d %v, want a failure", code, out)
	}

	if err := h.store.SaveRelations(ctx, []int{1}, []store.Relation{{AnimeID: 1, RelatedID: 2, Kind: "SEQUEL"}, {AnimeID: 1, RelatedID: 3, Kind: "SIDE_STORY"}}); err != nil {
		t.Fatal(err)
	}
	if _, err := h.store.RebuildFranchisesFor(ctx, []int{1, 2}, map[int]string{1: "2020-01-01", 2: "2021-01-01"}); err != nil {
		t.Fatal(err)
	}
	if err := h.store.MarkRelationsFetched(ctx, []int{1, 2, 3}); err != nil {
		t.Fatal(err)
	}
	titles := func() string {
		code, out := h.call(t, "GET", "/api/franchise?id=1", "")
		if code != http.StatusOK || out["incomplete"] != true {
			t.Fatalf("a season without its name: %d %v, want it said to be incomplete", code, out)
		}
		var got []string
		for _, s := range out["seasons"].([]any) {
			title, _ := s.(map[string]any)["title"].(string)
			got = append(got, title)
		}
		return strings.Join(got, ", ")
	}
	if got := titles(); got != "Bangumi, Show Two" {
		t.Errorf("English titles: %q", got)
	}
	if err := h.store.SetSetting(ctx, "display.titles", "romaji"); err != nil {
		t.Fatal(err)
	}
	if got := titles(); got != "Bangumi, Bangumi 2" {
		t.Errorf("romaji titles: %q", got)
	}
}

func TestAOneEpisodeEntryTakesEveryJimakuFile(t *testing.T) {
	var asked []string
	site := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if strings.HasSuffix(r.URL.Path, "/search") {
			io.WriteString(w, `[{"id":5}]`)
			return
		}
		asked = append(asked, r.URL.RawQuery)
		io.WriteString(w, `[{"name":"Title OVA.ja.srt","url":"x","size":60}]`)
	}))
	t.Cleanup(site.Close)
	h := newHarness(t, config.Config{}, nil)
	h.server.jimaku = jimaku.NewAt(site.URL, site.Client())
	ctx := t.Context()
	h.store.SetSetting(ctx, jimakuKey, "key")
	one, many := 1, 12
	if _, err := h.store.ImportList(ctx, []store.Anime{{ID: 1, Romaji: "OVA", Episodes: &one}, {ID: 2, Romaji: "Show", Episodes: &many}},
		nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	for _, id := range []int{1, 2} {
		if files, err := h.server.jimakuListFor(ctx, id, 1); err != nil || len(files) != 1 {
			t.Fatalf("show %d: %v %v", id, files, err)
		}
	}
	if strings.Join(asked, "|") != "|episode=1" {
		t.Errorf("asked %q, want no number for the OVA and episode 1 for the series", asked)
	}
}
