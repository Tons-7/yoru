package desktop

import (
	"os/exec"
	"syscall"
)

const createNoWindow = 0x08000000

func noConsole(cmd *exec.Cmd) {
	cmd.SysProcAttr = &syscall.SysProcAttr{CreationFlags: createNoWindow}
}
