package install

import (
	"os"
	"path/filepath"
	"testing"
	"time"
)

func TestAScannerHoldingTheNewFileDoesNotFailTheUpdate(t *testing.T) {
	exe := filepath.Join(t.TempDir(), "yoru.exe")
	os.WriteFile(exe, []byte("old"), 0o755)
	os.WriteFile(exe+".new", []byte("new"), 0o755)
	held, err := os.Open(exe + ".new")
	if err != nil {
		t.Fatal(err)
	}
	time.AfterFunc(300*time.Millisecond, func() { held.Close() })
	if err := swap(exe, exe+".new"); err != nil {
		t.Fatal(err)
	}
	if got, _ := os.ReadFile(exe); string(got) != "new" {
		t.Errorf("the program is %q", got)
	}
}
