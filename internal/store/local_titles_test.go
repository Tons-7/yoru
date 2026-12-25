package store

import (
	"context"
	"testing"
)

func TestLocalFilesNameShowsNeverOpened(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	if _, err := s.SaveCorpus(ctx, []CorpusEntry{corpusEntry(154587, "Sousou no Frieren", "Frieren")}); err != nil {
		t.Fatal(err)
	}
	if _, err := s.SaveLocalFiles(ctx, 1, []LocalFile{{Path: "a.mkv", Size: 1, AnimeID: 154587, Episode: 3}}); err != nil {
		t.Fatal(err)
	}
	files, err := s.LocalFiles(ctx, 0, false, Paging{Page: 1, PerPage: 10})
	if err != nil || len(files.Items) != 1 || files.Items[0].ShowTitle != "Sousou no Frieren" {
		t.Fatalf("files = %+v, %v; want the show's name from the title list", files.Items, err)
	}
}
