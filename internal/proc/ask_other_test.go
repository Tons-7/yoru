//go:build !windows

package proc

import (
	"os"
	"path/filepath"
	"runtime"
	"testing"
)

func TestAskingReadsTheAnswer(t *testing.T) {
	if runtime.GOOS == "darwin" {
		t.Skip("a Mac asks with osascript")
	}
	bin := t.TempDir()
	t.Setenv("PATH", bin)
	if yes, asked := Ask(t.Context(), "Exit?", "Text", "Exit", "Keep"); yes || asked {
		t.Errorf("with nothing to ask with: %v %v", yes, asked)
	}
	for code, want := range map[string][2]bool{"0": {true, true}, "1": {false, true}, "255": {false, false}} {
		if err := os.WriteFile(filepath.Join(bin, "zenity"), []byte("#!/bin/sh\nexit "+code+"\n"), 0o755); err != nil {
			t.Fatal(err)
		}
		if yes, asked := Ask(t.Context(), "Exit?", "Text", "Exit", "Keep"); yes != want[0] || asked != want[1] {
			t.Errorf("exit code %s: yes %v, asked %v", code, yes, asked)
		}
	}
}
