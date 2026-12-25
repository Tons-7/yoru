package library

import (
	"context"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
)

const frierenFile = "[SubsPlease] Sousou no Frieren - "

func scannedEpisode(t *testing.T, s *Scanner, episode int) bool {
	t.Helper()
	f, err := s.store.LocalEpisode(context.Background(), 154587, episode)
	if err != nil {
		t.Fatal(err)
	}
	return f.ID != 0
}

func TestAnEmptyMountPointKeepsItsFiles(t *testing.T) {
	if runtime.GOOS == "windows" {
		t.Skip("a drive that is off gives an error here, not an empty folder")
	}
	s, st := newScanner(t)
	root := t.TempDir()
	setRoots(t, st, root)
	show := filepath.Join(root, "Frieren")
	write(t, filepath.Join(show, frierenFile+"10 (1080p).mkv"), minEpisodeBytes+1)
	if rep := scanned(t, s); len(rep.Errors) != 0 {
		t.Fatalf("errors = %v", rep.Errors)
	}
	if err := os.RemoveAll(show); err != nil {
		t.Fatal(err)
	}
	rep := scanned(t, s)
	if rep.Missing != 0 || !scannedEpisode(t, s, 10) {
		t.Fatalf("report = %+v, want the files of an unmounted drive left as they were", rep)
	}
	if len(rep.Errors) != 1 || !strings.HasPrefix(rep.Errors[0], root+": ") {
		t.Fatalf("errors = %v, want the folder named", rep.Errors)
	}
}

func TestALinkToADriveThatIsOffKeepsItsFiles(t *testing.T) {
	s, st := newScanner(t)
	root, drive := t.TempDir(), filepath.Join(t.TempDir(), "drive")
	link := filepath.Join(root, "NAS")
	setRoots(t, st, root)
	write(t, filepath.Join(drive, frierenFile+"10 (1080p).mkv"), minEpisodeBytes+1)
	write(t, filepath.Join(root, frierenFile+"11 (1080p).mkv"), minEpisodeBytes+1)
	if runtime.GOOS == "windows" {
		if out, err := exec.Command("cmd", "/c", "mklink", "/J", link, drive).CombinedOutput(); err != nil {
			t.Skipf("mklink: %v %s", err, out)
		}
	} else if err := os.Symlink(drive, link); err != nil {
		t.Skip(err)
	}
	scanned(t, s)
	if !scannedEpisode(t, s, 10) || !scannedEpisode(t, s, 11) {
		t.Fatal("the first scan missed an episode")
	}
	if err := os.Rename(drive, drive+" away"); err != nil {
		t.Fatal(err)
	}
	if err := os.Remove(filepath.Join(root, frierenFile+"11 (1080p).mkv")); err != nil {
		t.Fatal(err)
	}
	rep := scanned(t, s)
	if !scannedEpisode(t, s, 10) || len(rep.Errors) != 1 {
		t.Fatalf("report = %+v, want the episode behind the link kept and the link named", rep)
	}
	if scannedEpisode(t, s, 11) || rep.Missing != 1 {
		t.Fatalf("report = %+v, want the deleted episode retired all the same", rep)
	}
}

func TestALinkedVideoFileIsFound(t *testing.T) {
	s, st := newScanner(t)
	root, elsewhere := t.TempDir(), t.TempDir()
	cache := filepath.Join(elsewhere, "cache")
	s.WithCacheDir(cache)
	setRoots(t, st, root)
	real, cached := filepath.Join(elsewhere, "a.mkv"), filepath.Join(cache, "b.mkv")
	write(t, real, minEpisodeBytes+1)
	write(t, cached, minEpisodeBytes+1)
	link := filepath.Join(root, frierenFile+"10 (1080p).mkv")
	if err := os.Symlink(real, link); err != nil {
		t.Skip(err)
	}
	if err := os.Symlink(cached, filepath.Join(root, frierenFile+"11 (1080p).mkv")); err != nil {
		t.Fatal(err)
	}
	if rep := scanned(t, s); rep.Video != 1 || !scannedEpisode(t, s, 10) {
		t.Fatalf("report = %+v, want the linked file and not the one in the cache", rep)
	}
	if err := os.Rename(real, real+" away"); err != nil {
		t.Fatal(err)
	}
	if rep := scanned(t, s); rep.Missing != 0 || !scannedEpisode(t, s, 10) {
		t.Fatalf("report = %+v, want the linked file kept while its drive is off", rep)
	}
}

func TestFolderNamesThatOnlyLookSkippable(t *testing.T) {
	s, st := newScanner(t)
	root := filepath.Join(t.TempDir(), "Extras")
	setRoots(t, st, root)
	write(t, filepath.Join(root, frierenFile+"10 (1080p).mkv"), minEpisodeBytes+1)
	write(t, filepath.Join(root, ".hack SIGN", frierenFile+"11 (1080p).mkv"), minEpisodeBytes+1)
	write(t, filepath.Join(root, ".trash", frierenFile+"12 (1080p).mkv"), minEpisodeBytes+1)
	write(t, filepath.Join(root, "Extras", frierenFile+"13 (1080p).mkv"), minEpisodeBytes+1)
	scanned(t, s)
	if !scannedEpisode(t, s, 10) {
		t.Error("a library folder named Extras scans as empty")
	}
	if !scannedEpisode(t, s, 11) {
		t.Error("the .hack folder was taken for a hidden one")
	}
	if scannedEpisode(t, s, 12) || scannedEpisode(t, s, 13) {
		t.Error("a hidden folder or an Extras folder inside the library was scanned")
	}
}

func TestShortEpisodesAreFoundAndSamplesAreNot(t *testing.T) {
	s, st := newScanner(t)
	root := t.TempDir()
	setRoots(t, st, root)
	write(t, filepath.Join(root, frierenFile+"10 (1080p).mkv"), 10<<20)
	for _, name := range []string{"Sample - 01.mkv", frierenFile + "11 (1080p) sample.mkv", "Frieren NCOP1.mkv", "Frieren_NCED_02.mkv",
		"Frieren PV 3.mkv", "interview.mkv", "Frieren S01E00.mkv"} {
		write(t, filepath.Join(root, name), 10<<20)
	}
	write(t, filepath.Join(root, frierenFile+"12 (1080p).mkv"), 1<<20)
	if rep := scanned(t, s); rep.Video != 1 || !scannedEpisode(t, s, 10) {
		t.Fatalf("report = %+v, want the short episode alone", rep)
	}
}
