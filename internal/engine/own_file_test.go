package engine

import (
	"bytes"
	"os"
	"path/filepath"
	"testing"
	"time"

	"yoru/internal/bt/storage"
)

func TestYourOwnFileInTheDownloadsPlaceIsUsed(t *testing.T) {
	f := newFixture(t)
	c := ctx(t)
	own := filepath.Join(f.cache, "Show Pack", "Show - 01.mkv")
	if err := os.MkdirAll(filepath.Dir(own), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(own, f.content["Show - 01.mkv"], 0o644); err != nil {
		t.Fatal(err)
	}

	in, err := f.client.Inspect(c, f.magnet)
	if err != nil {
		t.Fatal(err)
	}
	added, err := f.client.Add(c, f.magnet, in.Details.Files[0])
	if err != nil {
		t.Fatal(err)
	}
	if err := f.client.Await(c, added.ID, 20*time.Second); err != nil {
		t.Fatal(err)
	}
	d, err := f.client.Details(c, added.ID)
	if err != nil || filepath.Clean(d.OutputFolder) != filepath.Dir(own) {
		t.Fatalf("the download lives in %q, %v; want the folder of the file that is there", d.OutputFolder, err)
	}
	copies, _ := filepath.Glob(filepath.Join(f.cache, "*", "Show - 01.mkv"))
	if got, err := os.ReadFile(own); err != nil || !bytes.Equal(got, f.content["Show - 01.mkv"]) || len(copies) != 1 {
		t.Errorf("the file there was changed or copied: %d bytes, %v, %v", len(got), err, copies)
	}
	stats, err := f.client.Stats(c, added.ID)
	if err != nil || stats.Live == nil {
		t.Fatalf("stats = %+v, %v", stats, err)
	}
	if fetched := stats.Live.Snapshot.UsefulBytes; fetched > 64<<10 {
		t.Errorf("%d bytes were fetched; want at most the piece the file shares with the next one", fetched)
	}
}

func TestYourOwnFileOfTheSameNameIsLeftAlone(t *testing.T) {
	f := newFixture(t)
	c := ctx(t)
	own := filepath.Join(f.cache, "Show Pack", "Show - 01.mkv")
	if err := os.MkdirAll(filepath.Dir(own), 0o755); err != nil {
		t.Fatal(err)
	}
	mine := bytes.Repeat([]byte("my own video "), 30_000)
	if err := os.WriteFile(own, mine, 0o644); err != nil {
		t.Fatal(err)
	}
	untouched := func(when string) {
		t.Helper()
		if got, err := os.ReadFile(own); err != nil || !bytes.Equal(got, mine) {
			t.Fatalf("%s, the file that was there is %d bytes, %v; want it unchanged", when, len(got), err)
		}
	}

	in, err := f.client.Inspect(c, f.magnet)
	if err != nil {
		t.Fatal(err)
	}
	added, err := f.client.Add(c, f.magnet, in.Details.Files[0])
	if err != nil {
		t.Fatal(err)
	}
	if err := f.client.Await(c, added.ID, 20*time.Second); err != nil {
		t.Fatal(err)
	}
	d, err := f.client.Details(c, added.ID)
	if err != nil || filepath.Clean(d.OutputFolder) == filepath.Dir(own) {
		t.Fatalf("the download lives in %q, %v; want a folder of its own", d.OutputFolder, err)
	}
	if got, err := os.ReadFile(filepath.Join(d.OutputFolder, "Show - 01.mkv")); err != nil || !bytes.Equal(got, f.content["Show - 01.mkv"]) {
		t.Fatalf("the download itself is %d bytes, %v", len(got), err)
	}
	untouched("after the download")

	f.engine.Stop()
	f.start(t)
	if again, err := f.client.Details(ctx(t), added.ID); err != nil || again.OutputFolder != d.OutputFolder {
		t.Fatalf("after a restart the download lives in %q, %v; want %q", again.OutputFolder, err, d.OutputFolder)
	}
	if err := f.client.Delete(ctx(t), added.ID); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(d.OutputFolder); !os.IsNotExist(err) {
		t.Errorf("the removed download is still there: %v", err)
	}
	untouched("after removing the download")
}

func TestAHalfDownloadIsRecognisedAsOurs(t *testing.T) {
	dir := t.TempDir()
	mi, content := makePack(t, t.TempDir())
	info, err := mi.UnmarshalInfo()
	if err != nil {
		t.Fatal(err)
	}
	half := bytes.Clone(content["Show - 02.mkv"])
	clear(half[:len(half)/2])
	if err := os.MkdirAll(filepath.Join(dir, "Show Pack"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "Show Pack", "Show - 02.mkv"), half, 0o644); err != nil {
		t.Fatal(err)
	}
	s := files{base: dir, pieces: storage.NewMapPieceCompletion(), names: newLayout(dir)}
	if _, err := s.OpenTorrent(t.Context(), &info, mi.HashInfoBytes()); err != nil {
		t.Fatal(err)
	}
	if top := s.names.top(info.BestName(), mi.HashInfoBytes()); top != "Show Pack" {
		t.Errorf("a half download goes on in %q, want the folder it is in", top)
	}
}
