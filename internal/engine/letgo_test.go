package engine

import (
	"errors"
	"os"
	"path/filepath"
	"testing"
	"time"

	"yoru/internal/bt/metainfo"
)

func TestReincludedFileIsNoLongerFreed(t *testing.T) {
	was := freeRetry
	freeRetry = 20 * time.Millisecond
	t.Cleanup(func() { freeRetry = was })
	f := newFixture(t)
	c := ctx(t)
	in, err := f.client.Inspect(c, f.magnet)
	if err != nil {
		t.Fatal(err)
	}
	var id int
	for _, file := range in.Details.Files {
		added, err := f.client.Add(c, f.magnet, file)
		if err != nil {
			t.Fatal(err)
		}
		id = added.ID
	}
	if err := f.client.Await(c, id, 10*time.Second); err != nil {
		t.Fatal(err)
	}
	f.engine.mu.Lock()
	en := f.engine.byID[id]
	selected := en.selected[1]
	f.engine.mu.Unlock()
	if !selected {
		t.Fatal("the episode is not selected")
	}
	f.engine.retryFree(en, 1)
	if got, _ := os.ReadFile(filepath.Join(f.cache, "Show Pack", "Show - 02.mkv")); len(got) != len(f.content["Show - 02.mkv"]) {
		t.Fatal("an episode taken back was freed")
	}
}

func TestExpiredInspectionsAreLetGo(t *testing.T) {
	f := newFixture(t)
	if _, err := f.client.Inspect(ctx(t), f.magnet); err != nil {
		t.Fatal(err)
	}
	e := f.engine
	e.mu.Lock()
	var hash metainfo.Hash
	for h := range e.inspected {
		hash = h
	}
	if len(e.inspected) != 1 || len(e.expireInspectedLocked(time.Now())) != 1 {
		t.Fatalf("holds %d inspections before they expire, want 1", len(e.inspected))
	}
	tt := e.inspected[hash].t
	e.expireInspectedLocked(time.Now().Add(2 * inspectionTTL))
	left := len(e.inspected)
	e.mu.Unlock()
	if left != 0 {
		t.Fatalf("%d inspections left", left)
	}
	select {
	case <-tt.Closed():
	case <-time.After(5 * time.Second):
		t.Fatal("the torrent nobody added stayed open")
	}
}

func TestExpiredInspectionKeepsAnAddedTorrent(t *testing.T) {
	f := newFixture(t)
	c := ctx(t)
	in, err := f.client.Inspect(c, f.magnet)
	if err != nil {
		t.Fatal(err)
	}
	e := f.engine
	e.mu.Lock()
	held := map[metainfo.Hash]*inspection{}
	for h, i := range e.inspected {
		held[h] = i
	}
	e.mu.Unlock()
	if _, err := f.client.Add(c, f.magnet, in.Details.Files[0]); err != nil {
		t.Fatal(err)
	}
	e.mu.Lock()
	for h, i := range held {
		e.inspected[h] = i
	}
	e.expireInspectedLocked(time.Now().Add(2 * inspectionTTL))
	e.mu.Unlock()
	for _, i := range held {
		select {
		case <-i.t.Closed():
			t.Fatal("a torrent that was added is dropped when its inspection expires")
		default:
		}
	}
}

func TestMoveFileAcrossDrives(t *testing.T) {
	was := renameFile
	renameFile = func(string, string) error { return errors.New("different drive") }
	t.Cleanup(func() { renameFile = was })
	dir := t.TempDir()
	old, now := filepath.Join(dir, "old.mkv"), filepath.Join(dir, "new", "now.mkv")
	os.WriteFile(old, []byte("episode"), 0o644)
	if err := moveFile(old, now); err != nil {
		t.Fatal(err)
	}
	if b, _ := os.ReadFile(now); string(b) != "episode" || exists(old) || exists(now+".part") {
		t.Fatalf("moved %q, old left %v, part left %v", b, exists(old), exists(now+".part"))
	}

	taken := filepath.Join(dir, "taken")
	os.MkdirAll(filepath.Join(taken, "inside"), 0o755)
	os.WriteFile(old, []byte("episode"), 0o644)
	if err := moveFile(old, taken); err == nil {
		t.Fatal("moving over a folder succeeded")
	}
	if b, _ := os.ReadFile(old); string(b) != "episode" || exists(taken+".part") {
		t.Fatalf("a failed move left the source as %q and a part file: %v", b, exists(taken+".part"))
	}
}
