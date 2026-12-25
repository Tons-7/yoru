//go:build !windows

package power

import (
	"os"
	"os/exec"
	"runtime"
	"strconv"
	"syscall"
)

func lacksTool() bool {
	tool := "systemd-inhibit"
	if runtime.GOOS == "darwin" {
		tool = "caffeinate"
	}
	_, err := exec.LookPath(tool)
	return err != nil
}

func hold(why string) (func(), error) {
	pid := strconv.Itoa(os.Getpid())
	var cmd *exec.Cmd
	switch runtime.GOOS {
	case "darwin":
		cmd = exec.Command("caffeinate", "-i", "-w", pid)
	default:
		cmd = exec.Command("systemd-inhibit", "--what=idle:sleep", "--who=Yoru", "--why="+why, "--mode=block",
			"sh", "-c", "while kill -0 "+pid+" 2>/dev/null; do sleep 5; done")
	}
	cmd.SysProcAttr = &syscall.SysProcAttr{Setpgid: true}
	if err := startLasting(cmd, settles); err != nil {
		return nil, err
	}
	return func() { syscall.Kill(-cmd.Process.Pid, syscall.SIGTERM) }, nil
}
