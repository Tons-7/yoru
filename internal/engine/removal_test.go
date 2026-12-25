package engine

import (
	"bytes"
	"context"
	"errors"
	"os"
	"path/filepath"
	"runtime"
	"testing"
	"time"

	"yoru/internal/bt/metainfo"
	"yoru/internal/bt/storage"
	"yoru/internal/torrent"
)

func (f *fixture) episode(name string) string { return filepath.Join(f.cache, "Show Pack", name) }

func (f *fixture) complete(en *entry, piece int) bool {
	c, _ := f.engine.pieceStore().Get(metainfo.PieceKey{InfoHash: en.t.InfoHash(), Index: piece})
	return c.Complete
}

func TestNothingIsRemovedWhileTheFolderIsAway(t *testing.T) {
	f := newFixture(t)
	c := ctx(t)
	en := f.add(t, 0)
	if err := f.client.Await(c, en.id, 10*time.Second); err != nil {
		t.Fatal(err)
	}
	en = f.restartAlone(t)
	eventually(t, "the finished episode", func() bool { return completes(en, 0, 1, 2, 3) })
	away := f.cache + "-away"
	eventually(t, "the folder to be let go", func() bool { return os.Rename(f.cache, away) == nil })

	if err := f.client.DeleteFile(c, en.id, 0); !errors.Is(err, torrent.ErrUnavailable) {
		t.Errorf("removing an episode on a missing drive: %v", err)
	}
	if err := f.client.Delete(c, en.id); !errors.Is(err, torrent.ErrUnavailable) {
		t.Errorf("removing a download on a missing drive: %v", err)
	}
	if live, _ := f.client.Live(c); len(live) != 1 {
		t.Fatalf("%d downloads left, want the one whose files are still on the drive", len(live))
	}
	if !f.complete(en, 1) {
		t.Error("the episode's pieces were forgotten")
	}
	os.RemoveAll(f.cache)
	if err := os.Rename(away, f.cache); err != nil {
		t.Fatal(err)
	}
	if err := f.client.Delete(c, en.id); err != nil {
		t.Fatal(err)
	}
	if exists(f.episode("Show - 01.mkv")) {
		t.Error("the file stayed once its drive was back")
	}
}

func TestARemovedEpisodeStillOpenGoesAfterARestart(t *testing.T) {
	if runtime.GOOS != "windows" {
		t.Skip("only Windows keeps an open file")
	}
	f := newFixture(t)
	en := f.add(t, 0, 2)
	if err := f.client.Await(ctx(t), en.id, 10*time.Second); err != nil {
		t.Fatal(err)
	}
	path := f.episode("Show - 03.mkv")
	held, err := os.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer held.Close()
	if err := f.engine.deleteFile(en, 2); err != nil {
		t.Fatal(err)
	}
	f.restartAlone(t)
	time.Sleep(2 * janitorEvery)
	if !exists(path) {
		t.Fatal("the open file went, so this checks nothing")
	}
	held.Close()
	eventually(t, "the removed episode's file to go", func() bool { return !exists(path) })
}

type brokenStore struct{ storage.PieceCompletion }

func (brokenStore) Set(metainfo.PieceKey, bool) error { return errors.New("disk full") }

func TestAFileStaysWhenItsRemovalCannotBeSaved(t *testing.T) {
	f := newFixture(t)
	en := f.add(t, 2)
	if err := f.client.Await(ctx(t), en.id, 10*time.Second); err != nil {
		t.Fatal(err)
	}
	f.engine.mu.Lock()
	good := f.engine.pieces
	f.engine.pieces = brokenStore{good}
	f.engine.mu.Unlock()
	if err := f.engine.deleteFile(en, 2); err == nil {
		t.Error("the removal was reported as done")
	}
	if !exists(f.episode("Show - 03.mkv")) {
		t.Error("the file went though its pieces still count as there")
	}
	f.engine.mu.Lock()
	if !en.selected[2] || en.resting[2] {
		t.Error("the episode was kept but no longer downloads")
	}
	f.engine.mu.Unlock()
	f.engine.mu.Lock()
	f.engine.pieces = good
	f.engine.mu.Unlock()
}

func TestAPausedEpisodeKeepsThePiecesItShares(t *testing.T) {
	f := newFixture(t)
	en := f.add(t, 0, 1)
	if err := f.client.Await(ctx(t), en.id, 10*time.Second); err != nil {
		t.Fatal(err)
	}
	if err := f.engine.setFileIncluded(en, 0, false); err != nil {
		t.Fatal(err)
	}
	en = f.restartAlone(t)
	eventually(t, "the finished episode", func() bool { return completes(en, 0, 1, 2, 3, 4) })
	if err := f.engine.deleteFile(en, 1); err != nil {
		t.Fatal(err)
	}
	shared := en.t.Files()[1].BeginPieceIndex()
	if !f.complete(en, shared) {
		t.Error("the piece a paused episode ends with was forgotten")
	}
	if got, _ := os.ReadFile(f.episode("Show - 01.mkv")); !bytes.Equal(got, f.content["Show - 01.mkv"]) {
		t.Error("the paused episode changed")
	}
}

func TestAnAddWaitsForARemovalToEnd(t *testing.T) {
	f := newFixture(t)
	c := ctx(t)
	in, err := f.client.Inspect(c, f.magnet)
	if err != nil {
		t.Fatal(err)
	}
	en := f.add(t, 2)
	if err := f.client.Await(c, en.id, 10*time.Second); err != nil {
		t.Fatal(err)
	}
	f.engine.saveMu.Lock()
	removed := make(chan error, 1)
	go func() { removed <- f.engine.remove(en, true) }()
	eventually(t, "the removal to begin", func() bool {
		_, err := f.engine.entryByID(en.id)
		return err != nil
	})
	added := make(chan int, 1)
	go func() {
		if a, err := f.client.Add(c, f.magnet, in.Details.Files[2]); err == nil {
			added <- a.ID
		}
		close(added)
	}()
	short, cancel := context.WithTimeout(context.Background(), 200*time.Millisecond)
	defer cancel()
	if _, err := f.engine.add(short, f.magnet, ""); !errors.Is(err, context.DeadlineExceeded) {
		t.Errorf("an add during a removal ended with %v", err)
	}
	f.engine.saveMu.Unlock()
	if err := <-removed; err != nil {
		t.Fatal(err)
	}
	id := <-added
	if err := f.client.Await(c, id, 10*time.Second); err != nil {
		t.Fatal(err)
	}
	if got, _ := os.ReadFile(f.episode("Show - 03.mkv")); !bytes.Equal(got, f.content["Show - 03.mkv"]) {
		t.Error("the episode added again lost its file to the removal")
	}
}

func TestFilesWaitingToGoOutliveARestart(t *testing.T) {
	f := newFixture(t)
	if err := f.engine.Ensure(ctx(t)); err != nil {
		t.Fatal(err)
	}
	left := filepath.Join(f.cache, "Old Show - 01.mkv")
	outside := filepath.Join(t.TempDir(), "mine.mkv")
	for _, p := range []string{left, outside} {
		os.WriteFile(p, []byte("x"), 0o644)
		f.engine.doom(p, f.cache, errors.New("in use"))
	}
	f.engine.Stop()
	os.WriteFile(left, []byte("x"), 0o644)
	os.WriteFile(outside, []byte("x"), 0o644)
	f.start(t)
	if err := f.engine.Ensure(ctx(t)); err != nil {
		t.Fatal(err)
	}
	eventually(t, "the file left from the last run to go", func() bool { return !exists(left) })
	if !exists(outside) {
		t.Error("a file outside the episodes folder was removed")
	}
}

func TestAnEpisodeWaitingToGoIsFreedWhenItsPackIsBack(t *testing.T) {
	f := newFixture(t)
	en := f.add(t, 0)
	if err := f.client.Await(ctx(t), en.id, 10*time.Second); err != nil {
		t.Fatal(err)
	}
	path := f.episode("Show - 03.mkv")
	if err := os.WriteFile(path, f.content["Show - 03.mkv"], 0o644); err != nil {
		t.Fatal(err)
	}
	f.engine.doom(path, filepath.Dir(path), errors.New("in use"))
	f.engine.reap(time.Now())
	if exists(path) {
		t.Error("the removed episode of a pack added back stayed for good")
	}
	if !exists(f.episode("Show - 01.mkv")) {
		t.Error("the wanted episode went")
	}
}
