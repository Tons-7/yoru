package proc

import (
	"os"

	"golang.org/x/sys/windows"
)

var (
	ntdll            = windows.NewLazySystemDLL("ntdll.dll")
	ntSuspendProcess = ntdll.NewProc("NtSuspendProcess")
	ntResumeProcess  = ntdll.NewProc("NtResumeProcess")
)

func Pause(p *os.Process) error { return signal(p, ntSuspendProcess) }

func Resume(p *os.Process) error { return signal(p, ntResumeProcess) }

func EndPaused(int, string) bool { return false }

func signal(p *os.Process, call *windows.LazyProc) error {
	if err := call.Find(); err != nil {
		return err
	}
	var status uintptr
	if err := p.WithHandle(func(handle uintptr) { status, _, _ = call.Call(handle) }); err != nil {
		return err
	}
	if status != 0 {
		return windows.NTStatus(status)
	}
	return nil
}
