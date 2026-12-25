package engine

import (
	"bytes"
	"errors"
	"io/fs"
	"runtime"
	"strings"
	"syscall"
	"testing"
	"time"
)

func TestRemovingTheBadlyNamedEpisodeFreesTheRest(t *testing.T) {
	f := newFixture(t, slowSeed)
	en := f.add(t, 0)
	bad := &fs.PathError{Op: "open", Path: "Show: 01?.mkv", Err: syscall.EINVAL}
	f.engine.writeFailed(en, bad)
	c := ctx(t)
	if s, _ := f.client.Stats(c, en.id); s.Error == "" {
		t.Fatalf("a name the drive refuses is not an error: %+v", s)
	}
	f.engine.retryWrites(en, time.Now().Add(writeRetry))
	if s, _ := f.client.Stats(c, en.id); s.Error == "" {
		t.Fatal("a name the drive refuses is tried again by itself")
	}
	if err := f.client.DeleteFile(c, en.id, 0); err != nil {
		t.Fatal(err)
	}
	if again := f.add(t, 2); again != en {
		t.Fatal("the pack was added twice")
	}
	if err := f.client.Await(c, en.id, 20*time.Second); err != nil {
		t.Fatalf("another episode of the pack still fails: %v", err)
	}
}

func TestOnlyARefusedOpenIsABadName(t *testing.T) {
	for _, c := range []struct {
		err  error
		want bool
	}{
		{&fs.PathError{Op: "open", Err: syscall.EINVAL}, true},
		{&fs.PathError{Op: "mkdir", Err: syscall.EINVAL}, true},
		{&fs.PathError{Op: "write", Err: syscall.EINVAL}, false},
		{&fs.PathError{Op: "open", Err: syscall.EACCES}, false},
		{syscall.EINVAL, false},
	} {
		if got := refusedName(c.err); got != c.want {
			t.Errorf("%#v: %v, want %v", c.err, got, c.want)
		}
	}
}

func TestWriteErrorPausesThenRetries(t *testing.T) {
	f := newFixture(t, slowSeed)
	c := ctx(t)
	in, err := f.client.Inspect(c, f.magnet)
	if err != nil {
		t.Fatal(err)
	}
	added, err := f.client.Add(c, f.magnet, in.Details.Files[2])
	if err != nil {
		t.Fatal(err)
	}
	en, err := f.engine.entryByID(added.ID)
	if err != nil {
		t.Fatal(err)
	}
	f.engine.writeFailed(en, errors.New("disk full"))
	if s, _ := f.client.Stats(c, added.ID); !strings.Contains(s.Warning, "disk full") || s.Error != "" {
		t.Fatalf("after a failed write: %+v", s)
	}
	f.engine.retryWrites(en, time.Now())
	if s, _ := f.client.Stats(c, added.ID); s.Warning == "" {
		t.Fatal("retried before the wait")
	}
	f.engine.retryWrites(en, time.Now().Add(writeRetry))
	if s, _ := f.client.Stats(c, added.ID); s.Warning != "" {
		t.Fatalf("still stopped after the wait: %+v", s)
	}
	if err := f.client.Await(c, added.ID, 20*time.Second); err != nil {
		var status bytes.Buffer
		f.engine.cl.WriteStatus(&status)
		t.Fatalf("did not finish after the retry: %v\n%s", err, status.String())
	}
}

func TestPausedDownloadStaysPausedOnRetry(t *testing.T) {
	f := newFixture(t, slowSeed)
	c := ctx(t)
	in, _ := f.client.Inspect(c, f.magnet)
	added, err := f.client.Add(c, f.magnet, in.Details.Files[2])
	if err != nil {
		t.Fatal(err)
	}
	en, _ := f.engine.entryByID(added.ID)
	f.engine.writeFailed(en, errors.New("disk full"))
	if err := f.client.Pause(c, added.ID); err != nil {
		t.Fatal(err)
	}
	f.engine.retryWrites(en, time.Now().Add(writeRetry))
	if s, _ := f.client.Stats(c, added.ID); s.State != "paused" {
		t.Fatalf("a paused download resumed on the write retry: %q", s.State)
	}
}

func TestBadFileNameFailsTheDownload(t *testing.T) {
	f := newFixture(t, slowSeed)
	c := ctx(t)
	in, _ := f.client.Inspect(c, f.magnet)
	added, err := f.client.Add(c, f.magnet, in.Details.Files[2])
	if err != nil {
		t.Fatal(err)
	}
	en, _ := f.engine.entryByID(added.ID)
	bad := error(syscall.ENAMETOOLONG)
	if runtime.GOOS == "windows" {
		bad = syscall.Errno(206)
	}
	f.engine.writeFailed(en, bad)
	if s, _ := f.client.Stats(c, added.ID); s.Error == "" {
		t.Fatalf("a name the drive refuses is not an error: %+v", s)
	}
	f.engine.writeFailed(en, errStorageClosed)
	if s, _ := f.client.Stats(c, added.ID); s.Warning != "" {
		t.Errorf("a write after close was reported: %+v", s)
	}
}
