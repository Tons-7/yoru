//go:build !windows

package config

import (
	"os/exec"
	"runtime"
)

func OpenLink(url string) error {
	opener := "xdg-open"
	if runtime.GOOS == "darwin" {
		opener = "open"
	}
	cmd := exec.Command(opener, url)
	detach(cmd)
	return started(cmd)
}
