package library

import (
	"context"
	"io"
	"net/http"
	"net/http/httptest"
	"testing"
	"time"

	"yoru/internal/anilist"
	"yoru/internal/store"
)

func TestAPartOfTheListNeverReplacesTheWholeOne(t *testing.T) {
	st, _, _ := catalogueStore(t, &fakeCatalogue{})
	ctx := context.Background()
	body := `{"data":{"MediaListCollection":{"lists":[{"entries":[
		{"id":1,"mediaId":1,"status":"CURRENT","progress":3,"updatedAt":5,"media":{"id":1,"title":{"romaji":"One"}}},
		{"id":2,"mediaId":2,"status":"CURRENT","progress":4,"updatedAt":5,"media":{"id":2,"title":{"romaji":"Two"}}}]}]}}}`
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) { io.WriteString(w, body) }))
	defer srv.Close()
	imp := NewImporter(st, anilist.New(discard(), anilist.WithEndpoint(srv.URL), anilist.WithoutRateLimit()), discard())
	if res, err := imp.Run(ctx, 1, store.ImportReplace); err != nil || res.Entries != 2 {
		t.Fatalf("the whole list: %+v, %v", res, err)
	}

	body = `{"data":{"MediaListCollection":{"hasNextChunk":true,"lists":[{"entries":[
		{"id":1,"mediaId":1,"status":"CURRENT","progress":7,"updatedAt":9,"media":{"id":1,"title":{"romaji":"One"}}}]}]}}}`
	if _, err := imp.Run(ctx, 1, store.ImportReplace); err == nil {
		t.Error("a part of the list replaced the whole one")
	}
	if _, err := imp.Run(ctx, 1, store.ImportMerge); err != nil {
		t.Errorf("merging a part of the list: %v", err)
	}
	if got, err := st.ListProgress(ctx); err != nil || len(got) != 2 || got[1] != 7 || got[2] != 4 {
		t.Errorf("on the list %v, %v; want show 1 at 7 and show 2 still at 4", got, err)
	}
}

func TestAShowSavedWhileTheClockWasAheadIsCheckedAgain(t *testing.T) {
	st, conn, al := catalogueStore(t, &fakeCatalogue{status: map[int]string{4: "RELEASING"}})
	ctx := context.Background()
	imp := NewImporter(st, al, discard())
	if _, err := imp.Hydrate(ctx, []int{4}); err != nil {
		t.Fatal(err)
	}
	if _, err := conn.W.Exec(`UPDATE anime SET synced_at = ? WHERE id = 4`, time.Now().Add(5*time.Hour).Unix()); err != nil {
		t.Fatal(err)
	}
	if _, _, fresh, ok := imp.Kept(ctx, 4); !ok || fresh {
		t.Errorf("kept %v, fresh %v; want it checked again", ok, fresh)
	}
}
