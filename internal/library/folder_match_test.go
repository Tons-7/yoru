package library

import (
	"context"
	"path/filepath"
	"testing"

	"yoru/internal/store"
)

func folderOf(t *testing.T, st *store.Store, root string, names ...string) map[string]int {
	t.Helper()
	s := NewScanner(st, discard())
	setRoots(t, st, root)
	for _, name := range names {
		write(t, filepath.Join(root, filepath.FromSlash(name)), minEpisodeBytes+1)
	}
	if _, err := s.Scan(context.Background(), nil); err != nil {
		t.Fatal(err)
	}
	files, err := st.LocalFiles(context.Background(), 0, false, store.Paging{Page: 1, PerPage: 100})
	if err != nil {
		t.Fatal(err)
	}
	ids := map[string]int{}
	for _, f := range files.Items {
		rel, _ := filepath.Rel(root, f.Path)
		ids[filepath.ToSlash(rel)] = f.ID
	}
	return ids
}

func TestAFolderIsMatchedAtOnce(t *testing.T) {
	_, st := newScanner(t)
	ctx := context.Background()
	if _, err := st.SaveCorpus(ctx, []store.CorpusEntry{corpusShow(7, "TV", "Hidden Name")}); err != nil {
		t.Fatal(err)
	}
	ids := folderOf(t, st, realTempDir(t),
		"Show/[Grp] Odd Name - 25.mkv",
		"Show/[Grp] Odd Name - 26.mkv",
		"Show/[Grp] Odd Name - 36.mkv",
		"Show/[Grp] Odd Name - 37.mkv",
		"Show/[Grp] Odd Name - NCOP1.mkv",
		"Show/[Grp] Another Thing - 27.mkv",
		"Show/Season 2/[Grp] Odd Name - 28.mkv",
	)
	got, err := MatchFolder(ctx, st, ids["Show/[Grp] Odd Name - 26.mkv"], 7, 2)
	if err != nil {
		t.Fatal(err)
	}
	if got.Folder != "Show" || got.Files != 3 || got.First != 1 || got.Last != 12 || got.Left != 3 {
		t.Fatalf("match = %+v, want episodes 25, 26 and 36 as 1, 2 and 12, and three left alone", got)
	}
	for name, want := range map[string]int{"25": 1, "26": 2, "36": 12, "37": 0} {
		if n := got.Episodes[ids["Show/[Grp] Odd Name - "+name+".mkv"]]; n != want {
			t.Errorf("file %s is episode %d, want %d", name, n, want)
		}
	}

	if len(got.Before) != 3 || got.Before[0].AnimeID != 0 {
		t.Fatalf("before = %+v, want the three files as they were", got.Before)
	}

	if err := st.AssignLocalFiles(ctx, 7, got.Episodes); err != nil {
		t.Fatal(err)
	}
	if f, _ := st.LocalEpisode(ctx, 7, 12); f.ID != ids["Show/[Grp] Odd Name - 36.mkv"] || f.Confidence != 1 {
		t.Fatalf("episode 12 = %+v, want the file numbered 36, set by hand", f)
	}
	again, err := MatchFolder(ctx, st, ids["Show/[Grp] Odd Name - 25.mkv"], 8, 1)
	if err != nil || again.Files != 3 || again.Before[0].AnimeID != 7 {
		t.Fatalf("a wrong match can't be put right at once: %+v %v", again, err)
	}
}

func TestAFolderOfNumberedEpisodeNamesIsMatchedAtOnce(t *testing.T) {
	_, st := newScanner(t)
	ids := folderOf(t, st, realTempDir(t),
		"Show/01 - Pilot.mkv", "Show/02 - The Journey.mkv", "Show/03 - Home.mkv", "Show/Some Film.mkv")
	got, err := MatchFolder(context.Background(), st, ids["Show/01 - Pilot.mkv"], 7, 1)
	if err != nil || got.Files != 3 || got.First != 1 || got.Last != 3 || got.Left != 1 {
		t.Fatalf("match = %+v %v, want the three numbered files", got, err)
	}
}
