package corpus

import (
	"io"
	"net/http"
	"net/http/httptest"
	"testing"
)

func TestAnimeAPIAnswers(t *testing.T) {
	for name, c := range map[string]struct {
		status int
		body   string
		want   map[int]Entry
		fails  bool
	}{
		"empty":      {200, "", nil, true},
		"no anilist": {200, "title\tmyanimelist\nx\t1\n", nil, true},
		"refused":    {503, "", nil, true},
		"short and odd rows": {200, "title\tanilist\tmyanimelist\tanidb\r\na\t1\t11\t111\r\nb\t2\r\nc\r\nd\tnone\t4\t4\r\n\r\n",
			map[int]Entry{1: {AniListID: 1, MalID: 11, AniDBID: 111}, 2: {AniListID: 2}}, false},
		"no other columns": {200, "anilist\n5\n", map[int]Entry{5: {AniListID: 5}}, false},
	} {
		t.Run(name, func(t *testing.T) {
			srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
				w.WriteHeader(c.status)
				io.WriteString(w, c.body)
			}))
			defer srv.Close()
			f := NewFetcher()
			f.SetURL("animeapi", srv.URL)
			got, err := f.AnimeAPI(t.Context())
			if (err != nil) != c.fails || len(got) != len(c.want) {
				t.Fatalf("%+v, %v; want %+v, failing %v", got, err, c.want, c.fails)
			}
			for id, want := range c.want {
				if g := got[id]; g.AniListID != want.AniListID || g.MalID != want.MalID || g.AniDBID != want.AniDBID {
					t.Errorf("%d = %+v, want %+v", id, g, want)
				}
			}
		})
	}
}
