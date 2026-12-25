package proc

import (
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"testing"
	"time"
)

func TestRenameWaitsForAFileThatIsBrieflyHeld(t *testing.T) {
	dir := t.TempDir()
	from, to := filepath.Join(dir, "yoru.exe.new"), filepath.Join(dir, "yoru.exe")
	os.WriteFile(from, []byte("new"), 0o644)
	held, err := os.Open(from)
	if err != nil {
		t.Fatal(err)
	}
	time.AfterFunc(300*time.Millisecond, func() { held.Close() })
	if err := Rename(from, to); err != nil {
		t.Fatalf("a scanner that let go after a moment stopped it: %v", err)
	}
	if b, _ := os.ReadFile(to); string(b) != "new" {
		t.Errorf("%q", b)
	}
	at := time.Now()
	if err := Rename(from, to); !errors.Is(err, fs.ErrNotExist) || time.Since(at) > time.Second {
		t.Errorf("a missing file: %v after %v", err, time.Since(at))
	}
}
