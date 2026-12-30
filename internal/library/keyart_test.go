package library

import (
	"context"
	"io"
	"net/http"
	"net/http/httptest"
	"sync/atomic"
	"testing"

	"yoru/internal/metadata"
	"yoru/internal/store"
)

func TestKeyArtComesWithTheEpisodeList(t *testing.T) {
	st := openStore(t)
	ctx := context.Background()
	if _, err := st.ImportList(ctx, []store.Anime{{ID: 3, Romaji: "Show"}}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	var asked atomic.Int32
	site := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		asked.Add(1)
		io.WriteString(w, `{"episodes":{"1":{"episodeNumber":1}},"images":[{"coverType":"Fanart","url":"https://artworks.thetvdb.com/f.jpg"}]}`)
	}))
	t.Cleanup(site.Close)
	meta := metadata.New()
	meta.SetURL("anizip", site.URL)

	if err := NewEnricher(st, meta, discard()).fetchEpisodes(ctx, 3); err != nil {
		t.Fatal(err)
	}
	sources, err := st.ArtOf(ctx, 3)
	if err != nil || len(sources) != 1 || sources[0].Kind != store.ArtKey {
		t.Errorf("sources = %+v, err %v", sources, err)
	}
	if asked.Load() != 1 {
		t.Errorf("asked %d times", asked.Load())
	}
}
