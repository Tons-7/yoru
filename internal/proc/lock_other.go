//go:build !windows

package proc

import (
	"context"
	"errors"
	"os"
	"os/exec"
	"runtime"
	"strings"
	"syscall"
	"time"
)

func Lock(path string) (func(), error) {
	f, err := os.OpenFile(path, os.O_CREATE|os.O_RDWR, 0o644)
	if err != nil {
		return nil, err
	}
	if err := syscall.Flock(int(f.Fd()), syscall.LOCK_EX|syscall.LOCK_NB); err != nil {
		f.Close()
		if errors.Is(err, syscall.EWOULDBLOCK) || errors.Is(err, syscall.EACCES) {
			return nil, ErrHeld
		}
		return nil, err
	}
	return func() {
		syscall.Flock(int(f.Fd()), syscall.LOCK_UN)
		f.Close()
	}, nil
}

func DiskFull(err error) bool {
	return errors.Is(err, syscall.ENOSPC) || errors.Is(err, syscall.EDQUOT)
}

func Alert(title, text string) { box(title, text, "critical", "--error", "--error") }

func Tell(title, text string) { box(title, text, "informational", "--info", "--msgbox") }

func box(title, text, weight, zenity, kdialog string) {
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Minute)
	defer cancel()
	if runtime.GOOS == "darwin" {
		exec.CommandContext(ctx, "osascript",
			"-e", "on run argv",
			"-e", "display alert (item 1 of argv) message (item 2 of argv) as "+weight,
			"-e", "end run", title, text).Run()
		return
	}
	urgency := "normal"
	if weight == "critical" {
		urgency = weight
	}
	for _, try := range [][]string{
		{"zenity", zenity, "--no-markup", "--title", title, "--text", text},
		{"kdialog", "--title", title, kdialog, text},
		{"notify-send", "--urgency=" + urgency, title, text},
	} {
		if _, err := exec.LookPath(try[0]); err != nil {
			continue
		}
		exec.CommandContext(ctx, try[0], try[1:]...).Run()
		return
	}
}

func Ask(ctx context.Context, title, text, yes, no string) (chose, asked bool) {
	if runtime.GOOS == "darwin" {
		out, err := exec.CommandContext(ctx, "osascript",
			"-e", "on run argv",
			"-e", "display alert (item 1 of argv) message (item 2 of argv) as warning buttons {item 3 of argv, item 4 of argv} default button 2",
			"-e", "end run", title, text, yes, no).Output()
		return strings.TrimSpace(string(out)) == "button returned:"+yes, err == nil
	}
	for _, try := range [][]string{
		{"zenity", "--question", "--no-markup", "--default-cancel", "--title", title, "--text", text, "--ok-label", yes, "--cancel-label", no},
		{"kdialog", "--title", title, "--yes-label", yes, "--no-label", no, "--warningyesno", text},
	} {
		if _, err := exec.LookPath(try[0]); err != nil {
			continue
		}
		var said strings.Builder
		cmd := exec.CommandContext(ctx, try[0], try[1:]...)
		cmd.Stderr = &said
		err := cmd.Run()
		return err == nil, err == nil || answeredNo(cmd.ProcessState, said.String())
	}
	return false, false
}

func answeredNo(state *os.ProcessState, said string) bool {
	if state == nil || state.ExitCode() < 0 || state.ExitCode() > 2 {
		return false
	}
	said = strings.ToLower(said)
	return !strings.Contains(said, "open display") && !strings.Contains(said, "connect to display")
}
