//go:build !windows

package proc

import (
	"os/exec"
	"testing"
	"time"
)

func TestOnlyAPausedProgramOfThatNameIsEnded(t *testing.T) {
	cmd := exec.Command("sleep", "60")
	if err := cmd.Start(); err != nil {
		t.Skip(err)
	}
	gone := make(chan struct{})
	go func() {
		cmd.Wait()
		close(gone)
	}()
	t.Cleanup(func() { cmd.Process.Kill() })
	if EndPaused(cmd.Process.Pid, "sleep") {
		t.Fatal("a running program was ended")
	}
	if err := Pause(cmd.Process); err != nil {
		t.Fatal(err)
	}
	time.Sleep(200 * time.Millisecond)
	if EndPaused(cmd.Process.Pid, "ffmpeg") {
		t.Fatal("another program was ended")
	}
	if !EndPaused(cmd.Process.Pid, "sleep") {
		t.Fatal("the paused program was left behind")
	}
	select {
	case <-gone:
	case <-time.After(10 * time.Second):
		t.Fatal("it is still there")
	}
}
