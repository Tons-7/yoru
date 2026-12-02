//go:build !windows

package bt

import (
	"syscall"

	"golang.org/x/sys/unix"
)

func setReusePortSockOpts(fd uintptr) (err error) {
	if false {
		err = syscall.SetsockoptInt(int(fd), syscall.SOL_SOCKET, syscall.SO_REUSEADDR, 1)
		if err != nil {
			return
		}
	}
	err = syscall.SetsockoptInt(int(fd), syscall.SOL_SOCKET, unix.SO_REUSEPORT, 1)
	return
}

func setSockIPTOS(fd uintptr, val int) (err error) {
	return syscall.SetsockoptInt(int(fd), syscall.IPPROTO_IP, syscall.IP_TOS, val)
}
