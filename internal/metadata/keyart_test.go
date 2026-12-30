package metadata

import (
	"context"
	"io"
	"net/http"
	"testing"
)

func TestEpisodesReadsTheKeyArt(t *testing.T) {
	for images, want := range map[string]string{
		`[{"coverType":"Banner","url":"https://a/b.jpg"},{"coverType":"Fanart","url":"https://a/f.jpg"},{"coverType":"Fanart","url":"https://a/g.jpg"}]`: "https://a/f.jpg",
		`[{"type":"fanart","url":"https://a/t.jpg"}]`:      "https://a/t.jpg",
		`[{"coverType":"Poster","url":"https://a/p.jpg"}]`: "",
		`{"fanart":"https://a/f.jpg"}`:                     "",
		`null`:                                             "",
	} {
		c := testClient(t, "anizip", func(w http.ResponseWriter, r *http.Request) {
			io.WriteString(w, `{"episodes":{"1":{"episodeNumber":1}},"images":`+images+`}`)
		})
		got, err := c.Episodes(context.Background(), 1)
		if err != nil {
			t.Fatal(err)
		}
		if got.KeyArt != want || len(got.Episodes) != 1 {
			t.Errorf("%s: key art %q, %d episodes", images, got.KeyArt, len(got.Episodes))
		}
	}
}
