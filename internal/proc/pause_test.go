package proc

import (
	"os"
	"os/exec"
	"testing"
	"time"
)

func TestAPausedProgramWaitsAndGoesOn(t *testing.T) {
	if os.Getenv("YORU_PAUSE_CHILD") != "" {
		time.Sleep(300 * time.Millisecond)
		os.Exit(0)
	}
	cmd := exec.Command(os.Args[0], "-test.run", "^TestAPausedProgramWaitsAndGoesOn$")
	cmd.Env = append(os.Environ(), "YORU_PAUSE_CHILD=1")
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { cmd.Process.Kill() })
	if err := Pause(cmd.Process); err != nil {
		t.Fatal(err)
	}
	gone := make(chan error, 1)
	go func() { gone <- cmd.Wait() }()
	select {
	case <-gone:
		t.Fatal("it went on while paused")
	case <-time.After(2 * time.Second):
	}
	if err := Resume(cmd.Process); err != nil {
		t.Fatal(err)
	}
	select {
	case err := <-gone:
		if err != nil {
			t.Fatal(err)
		}
	case <-time.After(20 * time.Second):
		t.Fatal("it never went on")
	}
}
