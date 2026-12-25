//go:build !windows

package proc

import (
	"os"
	"os/exec"
	"strconv"
	"strings"
	"syscall"
)

func Pause(p *os.Process) error { return p.Signal(syscall.SIGSTOP) }

func Resume(p *os.Process) error { return p.Signal(syscall.SIGCONT) }

func EndPaused(pid int, program string) bool {
	out, err := exec.Command("ps", "-o", "stat=,args=", "-p", strconv.Itoa(pid)).Output()
	state, command, _ := strings.Cut(strings.TrimSpace(string(out)), " ")
	if err != nil || !strings.HasPrefix(state, "T") || !strings.Contains(command, program) {
		return false
	}
	return syscall.Kill(pid, syscall.SIGKILL) == nil
}
