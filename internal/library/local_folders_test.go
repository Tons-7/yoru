package library

import (
	"context"
	"io"
	"log/slog"
	"os"
	"path/filepath"
	"testing"

	"yoru/internal/match"
	"yoru/internal/store"
)

func TestAFilmInALibraryFolderPlaysFromDisk(t *testing.T) {
	s, st := newScanner(t)
	ctx := context.Background()
	if _, err := st.SaveCorpus(ctx, []store.CorpusEntry{
		{AniListID: 1, Kind: "MOVIE", Episodes: 1, Titles: []store.CorpusTitle{{Text: "Suzume no Tojimari", Kind: "primary"}}},
		{AniListID: 2, Kind: "TV", Episodes: 12, Titles: []store.CorpusTitle{{Text: "Bocchi the Rock!", Kind: "primary"}}},
		{AniListID: 3, Kind: "OVA", Episodes: 1, Titles: []store.CorpusTitle{{Text: "Hoshi no Koe", Kind: "primary"}}},
	}); err != nil {
		t.Fatal(err)
	}
	ix, err := st.BuildIndex(ctx)
	if err != nil {
		t.Fatal(err)
	}
	root := realTempDir(t)
	setRoots(t, st, root)
	film := filepath.Join(root, "[Group] Suzume no Tojimari [1080p].mkv")
	write(t, film, minEpisodeBytes+1)
	write(t, filepath.Join(root, "[Group] Bocchi the Rock! [1080p].mkv"), minEpisodeBytes+1)
	write(t, filepath.Join(root, "Hoshi no Koe S01E00 [1080p].mkv"), minEpisodeBytes+1)

	rep, err := s.Scan(ctx, ix)
	if err != nil || rep.Matched != 3 {
		t.Fatalf("scan = %+v, %v; want the three files matched", rep, err)
	}
	if f, _ := st.LocalEpisode(ctx, 1, 1); f.Path != film {
		t.Errorf("the film's only episode is %q, want the file", f.Path)
	}
	if f, _ := st.LocalEpisode(ctx, 2, 1); f.ID != 0 {
		t.Errorf("a series file with no number became episode 1: %+v", f)
	}
	if f, _ := st.LocalEpisode(ctx, 3, 1); f.ID != 0 {
		t.Errorf("an S01E00 file became episode 1: %+v", f)
	}
}

func TestAnUnpluggedDriveKeepsItsFilesWhenAnEpisodeIsOpened(t *testing.T) {
	_, st := newScanner(t)
	ctx := context.Background()
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	home, drive := t.TempDir(), filepath.Join(t.TempDir(), "drive")
	setRoots(t, st, home, drive)
	st.EnsureAnime(ctx, 1)
	away, near := filepath.Join(drive, "Show - 01 [1080p].mkv"), filepath.Join(home, "Show - 01 [720p].mkv")
	write(t, near, 1)
	if _, err := st.SaveLocalFiles(ctx, 1, []store.LocalFile{
		{Path: away, Size: 2, AnimeID: 1, Episode: 1, Confidence: 0.9, Resolution: "1080p"},
		{Path: near, Size: 1, AnimeID: 1, Episode: 1, Confidence: 0.9, Resolution: "720p"},
	}); err != nil {
		t.Fatal(err)
	}

	if f, ok := localCopy(ctx, st, log, 1, 1); !ok || f.Path != near {
		t.Fatalf("copy = %+v %v, want the one that can be read", f, ok)
	}
	if f, _ := st.LocalEpisode(ctx, 1, 1); f.Path != away {
		t.Fatalf("the unplugged drive's file was marked missing; first copy is now %q", f.Path)
	}

	if err := os.MkdirAll(drive, 0o755); err != nil {
		t.Fatal(err)
	}
	if f, ok := localCopy(ctx, st, log, 1, 1); !ok || f.Path != near {
		t.Fatalf("copy = %+v %v", f, ok)
	}
	if f, _ := st.LocalEpisode(ctx, 1, 1); f.Path != near {
		t.Fatalf("a file deleted from a drive that is there still counts: %q", f.Path)
	}
}

func TestOneUnreadableFolderDoesNotFreezeTheRest(t *testing.T) {
	_, st := newScanner(t)
	ctx := context.Background()
	root := realTempDir(t)
	locked, gone, twin := filepath.Join(root, "Lo%ked_1", "a.mkv"), filepath.Join(root, "Show", "b.mkv"), filepath.Join(root, "LoXkedX1", "c.mkv")
	if _, err := st.SaveLocalFiles(ctx, 1, []store.LocalFile{{Path: locked, Size: 1}, {Path: gone, Size: 1}, {Path: twin, Size: 1}}); err != nil {
		t.Fatal(err)
	}
	if n, err := st.SweepLocal(ctx, 2, []string{root}, filepath.Join(root, "Lo%ked_1")); err != nil || n != 2 {
		t.Fatalf("swept %d, %v; want the two files outside the unreadable folder", n, err)
	}
	left, _ := st.LocalFiles(ctx, 0, false, store.Paging{Page: 1, PerPage: 10})
	if len(left.Items) != 1 || left.Items[0].Path != locked {
		t.Fatalf("left = %+v, want only the unreadable folder's file", left.Items)
	}
}

func TestScanWithNoFoldersLeftRetiresTheirFiles(t *testing.T) {
	s, st := newScanner(t)
	ctx := context.Background()
	st.EnsureAnime(ctx, 1)
	if _, err := st.SaveLocalFiles(ctx, 1, []store.LocalFile{{Path: "gone/Show - 01.mkv", Size: 1, AnimeID: 1, Episode: 1}}); err != nil {
		t.Fatal(err)
	}
	setRoots(t, st)
	rep, err := s.Scan(ctx, match.NewIndex())
	if err != nil || rep.Missing != 1 {
		t.Fatalf("scan = %+v, %v; want the removed folder's file retired", rep, err)
	}
	if f, _ := st.LocalEpisode(ctx, 1, 1); f.ID != 0 {
		t.Fatal("a removed folder's file still plays")
	}
}
