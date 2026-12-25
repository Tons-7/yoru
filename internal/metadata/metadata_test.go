package metadata

import (
	"context"
	"errors"
	"io"
	"net/http"
	"testing"
	"time"
)

func testClient(t *testing.T, name string, h http.HandlerFunc) *Client {
	t.Helper()
	c := New()
	c.SetURL(name, serve(t, h))
	return c
}

const anizipJSON = `{
  "titles": {"en": "Frieren", "x-jat": "Sousou no Frieren"},
  "mappings": {"mal_id": 52991, "anidb_id": 17617, "thetvdb_id": 424536},
  "episodes": {
    "1": {"episode":"1","episodeNumber":1,"seasonNumber":1,"absoluteEpisodeNumber":1,
          "title":{"en":"The Journey's End","ja":"冒険の終わり"},
          "overview":"An overview.","image":"https://example/1.jpg",
          "airDate":"2023-09-29","airdate":"2023-09-29","runtime":24,"anidbEid":260525},
    "2": {"episode":"2","episodeNumber":2,"absoluteEpisodeNumber":2,
          "title":{"en":"It Didn't Have to Be Magic"},"airDate":"2023-09-29","runtime":24},
    "S1": {"episode":"S1","title":{"en":"A Special"},"airDate":"2024-01-01"}
  }
}`

func TestEpisodesSkipsSpecials(t *testing.T) {
	c := testClient(t, "anizip", func(w http.ResponseWriter, r *http.Request) {
		io.WriteString(w, anizipJSON)
	})

	got, err := c.Episodes(context.Background(), 154587)
	if err != nil {
		t.Fatal(err)
	}

	if len(got.Episodes) != 2 {
		t.Fatalf("got %d episodes, want 2", len(got.Episodes))
	}
	if got.MalID != 52991 || got.AniDBID != 17617 {
		t.Errorf("mappings = %+v", got)
	}

	var first Episode
	for _, e := range got.Episodes {
		if e.Number == 1 {
			first = e
		}
	}
	if first.TitleEN != "The Journey's End" {
		t.Errorf("title = %q", first.TitleEN)
	}
	if first.TitleJA != "冒険の終わり" {
		t.Errorf("japanese title = %q", first.TitleJA)
	}
	if first.AirDate == 0 {
		t.Error("air date not parsed")
	}
	if first.Runtime != 24 || first.AniDBID != 260525 {
		t.Errorf("episode = %+v", first)
	}
}

func TestEpisodesAirAtBroadcastTime(t *testing.T) {
	c := testClient(t, "anizip", func(w http.ResponseWriter, r *http.Request) {
		io.WriteString(w, `{"episodes": {
		  "9":  {"episode":"9","airDate":"2026-10-19","airDateUtc":"2026-10-19T14:00:00Z","airdate":"2026-10-20"},
		  "10": {"episode":"10","airDate":"2026-10-26","airdate":"2026-10-27"},
		  "11": {"episode":"11","airdate":"2026-11-03"}}}`)
	})

	got, err := c.Episodes(context.Background(), 1)
	if err != nil {
		t.Fatal(err)
	}
	want := map[int]string{
		9:  "2026-10-19T14:00:00Z",
		10: "2026-10-26T15:00:00Z",
		11: "2026-11-03T15:00:00Z",
	}
	for _, e := range got.Episodes {
		if at := time.Unix(e.AirDate, 0).UTC().Format(time.RFC3339); at != want[e.Number] {
			t.Errorf("episode %d airs %s, want %s", e.Number, at, want[e.Number])
		}
	}
}

func TestEpisodesEmptyResponse(t *testing.T) {
	c := testClient(t, "anizip", func(w http.ResponseWriter, r *http.Request) {
		w.WriteHeader(http.StatusNotFound)
	})

	got, err := c.Episodes(context.Background(), 1)
	if err != nil {
		t.Fatalf("a 404 should not be an error: %v", err)
	}
	if len(got.Episodes) != 0 {
		t.Fatalf("got %d episodes", len(got.Episodes))
	}
}

const fillerJSON = `[
  {"slug":"naruto","title":"Naruto","mappings":{"anilist_id":20,"mal_id":20},
   "episodes":[
     {"episode":1,"title":"Enter","type":"manga-canon","aired_date":"2002-10-03"},
     {"episode":26,"title":"Special","type":"filler","aired_date":"2003-04-02"},
     {"episode":27,"title":"Partly","type":"mixed-manga","aired_date":"2003-04-09"},
     {"episode":28,"title":"Original","type":"anime-canon","aired_date":"2003-04-16"}
   ]},
  {"slug":"no-mappings","title":"Unmapped","mappings":{},
   "episodes":[{"episode":1,"type":"filler"}]}
]`

func TestFillersParsesAllCategories(t *testing.T) {
	c := testClient(t, "filler", func(w http.ResponseWriter, r *http.Request) {
		io.WriteString(w, fillerJSON)
	})

	got, err := c.Fillers(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	if len(got) != 4 {
		t.Fatalf("got %d entries, want 4", len(got))
	}

	kinds := map[int]string{}
	for _, f := range got {
		kinds[f.Episode] = f.Kind
		if f.MalID != 20 || f.AniListID != 20 {
			t.Errorf("episode %d mapping = mal %d anilist %d", f.Episode, f.MalID, f.AniListID)
		}
	}

	want := map[int]string{1: "manga-canon", 26: "filler", 27: "mixed", 28: "anime-canon"}
	for ep, kind := range want {
		if kinds[ep] != kind {
			t.Errorf("episode %d = %q, want %q", ep, kinds[ep], kind)
		}
	}
}

func TestFillersTreatsMissingFileAsError(t *testing.T) {
	c := testClient(t, "filler", func(w http.ResponseWriter, r *http.Request) {
		w.WriteHeader(http.StatusNotFound)
	})

	if _, err := c.Fillers(context.Background()); err == nil {
		t.Fatal("a 404 on the bulk dataset must be an error")
	}
}

func TestFillersRejectsEmptyDataset(t *testing.T) {
	c := testClient(t, "filler", func(w http.ResponseWriter, r *http.Request) {
		io.WriteString(w, `[]`)
	})

	if _, err := c.Fillers(context.Background()); err == nil {
		t.Fatal("an empty dataset should be reported rather than silently accepted")
	}
}

func TestNormaliseKind(t *testing.T) {
	tests := map[string]string{
		"manga-canon": "manga-canon", "Manga Canon": "manga-canon",
		"anime-canon": "anime-canon", "mixed-manga": "mixed",
		"filler": "filler", "": "unknown",
	}
	for in, want := range tests {
		if got := normaliseKind(in); got != want {
			t.Errorf("normaliseKind(%q) = %q, want %q", in, got, want)
		}
	}
}

func TestSkips(t *testing.T) {
	c := testClient(t, "aniskip", func(w http.ResponseWriter, r *http.Request) {
		io.WriteString(w, `{"found":true,"results":[
		  {"interval":{"startTime":128.0,"endTime":218.0},"skipType":"op","skipId":"a"},
		  {"interval":{"startTime":1343.0,"endTime":1433.0},"skipType":"ed","skipId":"b"},
		  {"interval":{"startTime":50.0,"endTime":50.0},"skipType":"recap","skipId":"c"}
		]}`)
	})

	got, err := c.Skips(context.Background(), 16498, 1, 1440)
	if err != nil {
		t.Fatal(err)
	}
	if len(got) != 2 {
		t.Fatalf("got %d skips, want 2", len(got))
	}
	if got[0].Kind != "op" || got[0].Start != 128 || got[0].End != 218 {
		t.Errorf("opening = %+v", got[0])
	}
}

func TestSkipsGivesUpOnASilentSite(t *testing.T) {
	quiet := make(chan struct{})
	c := testClient(t, "aniskip", func(w http.ResponseWriter, r *http.Request) { <-quiet })
	t.Cleanup(func() { close(quiet) })
	ctx, cancel := context.WithTimeout(context.Background(), 3*requestWait)
	defer cancel()
	if _, err := c.Skips(ctx, 1, 1, 1440); err == nil {
		t.Fatal("a site that never answered gave skip times")
	}
	if ctx.Err() != nil {
		t.Error("the known skip buttons waited for a site that never answers")
	}
}

func TestEpisodeTitlesUseApostrophes(t *testing.T) {
	c := testClient(t, "anizip", func(w http.ResponseWriter, r *http.Request) {
		io.WriteString(w, "{\"episodes\":{\"1\":{\"episode\":\"1\",\"title\":{\"en\":\"The Journey`s End\"}}}}")
	})
	got, err := c.Episodes(context.Background(), 1)
	if err != nil || len(got.Episodes) != 1 || got.Episodes[0].TitleEN != "The Journey's End" {
		t.Errorf("episodes = %+v, %v", got.Episodes, err)
	}
}

func TestSkipsNotFound(t *testing.T) {
	c := testClient(t, "aniskip", func(w http.ResponseWriter, r *http.Request) {
		io.WriteString(w, `{"found":false,"results":[]}`)
	})

	got, err := c.Skips(context.Background(), 1, 1, 1440)
	if err != nil || len(got) != 0 {
		t.Fatalf("got %d skips, err %v", len(got), err)
	}

	if got, _ := c.Skips(context.Background(), 0, 1, 1440); got != nil {
		t.Error("querying without a mal id should do nothing")
	}
}

func TestFlagsReadsRecap(t *testing.T) {
	c := testClient(t, "tenrai", func(w http.ResponseWriter, r *http.Request) {
		io.WriteString(w, `{"data":[
		  {"mal_id":25,"filler":false,"recap":false},
		  {"mal_id":26,"filler":true,"recap":true},
		  {"mal_id":27,"filler":true,"recap":false}
		],"pagination":{"last_visible_page":1,"has_next_page":false}}`)
	})

	got, err := c.Listing(context.Background(), 20)
	if err != nil {
		t.Fatal(err)
	}
	if len(got.Flags) != 2 {
		t.Fatalf("got %d flagged episodes, want 2", len(got.Flags))
	}

	var recap EpisodeFlags
	for _, f := range got.Flags {
		if f.Episode == 26 {
			recap = f
		}
	}
	if !recap.Filler || !recap.Recap {
		t.Fatalf("episode 26 = %+v", recap)
	}
}

func TestListingReadsTitlesAndDates(t *testing.T) {
	c := testClient(t, "tenrai", func(w http.ResponseWriter, r *http.Request) {
		io.WriteString(w, `{"data":[
		  {"mal_id":1,"title":"Ilse's Notebook","title_japanese":"イルゼの手帳","aired":"2013-12-09T00:00:00+00:00","duration":1398.5,"synopsis":"A scout writes.","recap":true,
		   "score":4.31,"forum_url":"https://myanimelist.net/forum/?topicid=1"},
		  {"mal_id":2,"title":"Episode 2","title_japanese":null,"aired":null,"duration":null,"synopsis":null,"score":null,"forum_url":"javascript:alert(1)"}
		],"pagination":{"last_visible_page":1,"has_next_page":false}}`)
	})

	got, err := c.Listing(context.Background(), 20)
	if err != nil || len(got.Episodes) != 2 || len(got.Flags) != 1 {
		t.Fatalf("listing = %+v, err %v", got, err)
	}
	want := EpisodeScore{Episode: 1, Score: 4.31, Forum: "https://myanimelist.net/forum/?topicid=1"}
	if len(got.Scores) != 1 || got.Scores[0] != want {
		t.Errorf("scores = %+v, want only %+v", got.Scores, want)
	}
	first := got.Episodes[0]
	if first.Number != 1 || first.TitleEN != "Ilse's Notebook" || first.TitleJA != "イルゼの手帳" || first.Overview != "A scout writes." {
		t.Errorf("episode 1 = %+v", first)
	}
	if first.Runtime != 23 || first.AirDate != 1386547200+15*3600 {
		t.Errorf("runtime %d, air date %d", first.Runtime, first.AirDate)
	}
	if second := got.Episodes[1]; second.Number != 2 || second.TitleEN != "" || second.AirDate != 0 {
		t.Errorf("episode 2 = %+v", second)
	}
}

func TestFlagsWithoutMalID(t *testing.T) {
	c := New()
	if got, err := c.Listing(context.Background(), 0); got.Flags != nil || err != nil {
		t.Fatalf("got %v, err %v", got, err)
	}
}

func TestParseDate(t *testing.T) {
	tests := map[string]bool{
		"2023-09-29":           true,
		"2023-09-29T00:00:00Z": true,
		"":                     false,
		"not a date":           false,
	}
	for in, wantParsed := range tests {
		got := parseDate(in)
		if (got != 0) != wantParsed {
			t.Errorf("parseDate(%q) = %d", in, got)
		}
	}
}

func TestFlagsDownIsAnError(t *testing.T) {
	c := testClient(t, "tenrai", func(w http.ResponseWriter, r *http.Request) {
		http.Error(w, "gateway timeout", http.StatusGatewayTimeout)
	})
	if _, err := c.Listing(context.Background(), 20); err == nil || errors.Is(err, ErrNotListed) {
		t.Fatalf("err = %v, want a failure that is not ErrNotListed", err)
	}
}

func TestFlagsNotListedUntilListed(t *testing.T) {
	var listed bool
	c := testClient(t, "tenrai", func(w http.ResponseWriter, r *http.Request) {
		if !listed {
			http.NotFound(w, r)
			return
		}
		io.WriteString(w, `{"data":[{"mal_id":3,"filler":false,"recap":true}],
		  "pagination":{"has_next_page":false}}`)
	})

	if _, err := c.Listing(context.Background(), 20); !errors.Is(err, ErrNotListed) {
		t.Fatalf("err = %v, want ErrNotListed", err)
	}
	listed = true
	got, err := c.Listing(context.Background(), 20)
	if err != nil || len(got.Flags) != 1 || !got.Flags[0].Recap {
		t.Fatalf("got %+v, %v; want the recap", got, err)
	}
}

func TestFillerSiteEpisodesParsesRows(t *testing.T) {
	c := testClient(t, "fillershow", func(w http.ResponseWriter, r *http.Request) {
		io.WriteString(w, `
		<table><tbody>
		<tr class="manga_canon odd" id="eps-1"><td class="Number">1</td></tr>
		<tr class="filler even" id="eps-2"><td class="Number">2</td></tr>
		<tr class="mixed_canon/filler odd" id="eps-3"><td class="Number">3</td></tr>
		<tr class="anime_canon even" id="eps-1187"><td class="Number">1187</td></tr>
		</tbody></table>`)
	})

	got, err := c.FillerSiteEpisodes(context.Background(), "detective-conan")
	if err != nil {
		t.Fatal(err)
	}
	want := map[int]string{1: "manga-canon", 2: "filler", 3: "mixed", 1187: "anime-canon"}
	if len(got) != len(want) {
		t.Fatalf("got %d rows, want %d: %+v", len(got), len(want), got)
	}
	for _, f := range got {
		if want[f.Episode] != f.Kind {
			t.Errorf("episode %d = %q, want %q", f.Episode, f.Kind, want[f.Episode])
		}
	}
}

func TestFillerSiteShowsMatchesEitherTitle(t *testing.T) {
	c := testClient(t, "fillersite", func(w http.ResponseWriter, r *http.Request) {
		io.WriteString(w, `
		<a href="/shows/detective-conan" rel="nofollow">Detective Conan</a>
		<a href="/shows/certain-magical-index">A Certain Magical Index (Toaru Majutsu No Index)</a>`)
	})

	index, err := c.FillerSiteShows(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	for title, want := range map[string]string{
		"Detective Conan":         "detective-conan",
		"detective conan":         "detective-conan",
		"A Certain Magical Index": "certain-magical-index",
		"Toaru Majutsu no Index":  "certain-magical-index",
	} {
		if got := index[NormaliseTitle(title)]; got != want {
			t.Errorf("%q resolved to %q, want %q", title, got, want)
		}
	}
}
