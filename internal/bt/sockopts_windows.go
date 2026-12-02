package bt

import "golang.org/x/sys/windows"

func setReusePortSockOpts(fd uintptr) (err error) {
	return windows.SetsockoptInt(windows.Handle(fd), windows.SOL_SOCKET, windows.SO_REUSEADDR, 1)
}

func setSockIPTOS(fd uintptr, val int) (err error) {
	return nil
}
