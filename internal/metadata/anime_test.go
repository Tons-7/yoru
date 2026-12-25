package metadata

import (
	"context"
	"io"
	"net/http"
	"testing"
	"time"
)

func TestMyAnimeListFactsReadLikeAniListOnes(t *testing.T) {
	body := ""
	c := testClient(t, "tenrai-anime", func(w http.ResponseWriter, r *http.Request) { io.WriteString(w, body) })
	for _, tc := range []struct {
		body string
		want AnimeDetail
	}{
		{`"type":"TV","status":"Currently Airing","duration":"24 min per ep","season":"fall","year":2026,"score":7.54`,
			AnimeDetail{Format: "TV", Status: "RELEASING", Duration: 24, Season: "FALL", Year: 2026, Score: 75}},
		{`"type":"Movie","status":"Finished Airing","duration":"1 hr 52 min"`,
			AnimeDetail{Format: "MOVIE", Status: "FINISHED", Duration: 112}},
		{`"type":"TV Special","status":"Not yet aired","duration":"Unknown","season":null,"score":null`,
			AnimeDetail{Format: "SPECIAL", Status: "NOT_YET_RELEASED"}},
	} {
		body = `{"data":{"mal_id":5,` + tc.body + `}}`
		got, err := c.Anime(context.Background(), 5)
		if err != nil {
			t.Fatal(err)
		}
		if got.Format != tc.want.Format || got.Status != tc.want.Status || got.Duration != tc.want.Duration ||
			got.Season != tc.want.Season || got.Year != tc.want.Year || got.Score != tc.want.Score {
			t.Errorf("%s\ngave %+v", tc.body, got)
		}
	}
}

func TestAnimeRetriesABusyHost(t *testing.T) {
	asked := 0
	c := testClient(t, "tenrai-anime", func(w http.ResponseWriter, r *http.Request) {
		asked++
		if asked == 1 {
			http.Error(w, "gateway timeout", http.StatusGatewayTimeout)
			return
		}
		io.WriteString(w, `{"data":{"mal_id":208685,"title":"A MAL-only show","episodes":8}}`)
	})

	c.retryWait = time.Millisecond
	got, err := c.Anime(context.Background(), 208685)
	if err != nil {
		t.Fatal(err)
	}
	if got.MalID != 208685 || got.Romaji != "A MAL-only show" || asked != 2 {
		t.Fatalf("got %+v after %d requests", got, asked)
	}
}
