package transcode

import (
	"context"
	"io"
	"log/slog"
	"os"
	"sync"
	"testing"
	"time"
)

func TestTwoReleasesOfAnEpisodePlaySideBySide(t *testing.T) {
	ffmpeg, ffprobe := binaries(t)
	first := testMKV(t, ffmpeg, 20)
	second := testMKV(t, ffmpeg, 20)
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	m := NewManager(ffmpeg, ffprobe, t.TempDir(), "libx264", log)
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Minute)
	defer cancel()

	old, err := m.Open(ctx, "1-1", first)
	if err != nil {
		t.Fatal(err)
	}
	if err := old.WaitSegment(ctx, 0, 60*time.Second); err != nil {
		t.Fatal(err)
	}

	fresh, err := m.Open(ctx, "1-1", second)
	if err != nil {
		t.Fatal(err)
	}
	if fresh == old {
		t.Fatal("a different source returned the old session")
	}
	if got, _ := m.Get("1-1"); got != old || old.Holders() != 1 {
		t.Fatal("opening another release ended the one being watched")
	}
	if got, _ := m.Get(fresh.ID); got != fresh || BaseID(fresh.ID) != "1-1" {
		t.Fatalf("the manager does not hold the new session, named %s", fresh.ID)
	}
	if err := fresh.WaitSegment(ctx, 0, 60*time.Second); err != nil {
		t.Fatalf("new session cannot produce: %v", err)
	}
	if err := old.WaitSegment(ctx, 1, 60*time.Second); err != nil {
		t.Fatalf("the first release stopped: %v", err)
	}
	if again, err := m.Open(ctx, "1-1", second); err != nil || again != fresh || fresh.Holders() != 2 {
		t.Fatalf("the second release opened again: %v, %v", again, err)
	}
	m.Close(fresh.ID)

	if !m.Close("1-1") {
		t.Fatal("closing the sole holder did not release the session")
	}
	if _, ok := m.Get("1-1"); ok {
		t.Fatal("session survives its close")
	}
	if again, err := m.Open(ctx, "1-1", second); err != nil || again != fresh {
		t.Fatalf("with the first closed, the second release opened anew: %v", err)
	}
	if _, err := os.Stat(fresh.dir); err != nil {
		t.Fatal("closing one release removed the other's folder")
	}
	m.Close(fresh.ID)
	m.Close(fresh.ID)
}

func TestTwoReleasesOpenedAtOnceBothPlay(t *testing.T) {
	ffmpeg, ffprobe := binaries(t)
	files := []string{testMKV(t, ffmpeg, 8), testMKV(t, ffmpeg, 8)}
	m := NewManager(ffmpeg, ffprobe, t.TempDir(), "libx264", slog.New(slog.NewTextHandler(io.Discard, nil)))
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Minute)
	defer cancel()
	opened := make([]*Session, len(files))
	var both sync.WaitGroup
	for i, file := range files {
		both.Go(func() { opened[i], _ = m.Open(ctx, "1-1", file) })
	}
	both.Wait()
	for i, s := range opened {
		if s == nil || s.Source != files[i] {
			t.Fatalf("release %d did not open", i)
		}
		if held, _ := m.Get(s.ID); held != s {
			t.Errorf("release %d is not held as %s", i, s.ID)
		}
		defer m.Close(s.ID)
	}
}
