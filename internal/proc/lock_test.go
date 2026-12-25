package proc

import (
	"errors"
	"path/filepath"
	"testing"
)

func TestLockIsExclusiveUntilReleased(t *testing.T) {
	path := filepath.Join(t.TempDir(), "yoru.lock")
	release, err := Lock(path)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := Lock(path); !errors.Is(err, ErrHeld) {
		t.Fatalf("a second lock on the same file: %v, want ErrHeld", err)
	}
	if _, err := Lock(t.TempDir()); err == nil || errors.Is(err, ErrHeld) {
		t.Fatalf("a path that can't be opened: %v, and nobody holds it", err)
	}
	release()
	again, err := Lock(path)
	if err != nil {
		t.Fatalf("after release: %v", err)
	}
	again()
}
