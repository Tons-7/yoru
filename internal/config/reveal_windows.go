package config

import (
	"os/exec"
	"path/filepath"
	"syscall"

	"golang.org/x/sys/windows"
)

func DownloadsFolder() string {
	dir, _ := windows.KnownFolderPath(windows.FOLDERID_Downloads, windows.KF_FLAG_DEFAULT)
	return dir
}

func Reveal(path string) error {
	return explore(`explorer /select,"`+path+`"`, filepath.Dir(path))
}

func OpenFolder(path string) error {
	return explore(`explorer "`+path+`"`, path)
}

func explore(line, shows string) error {
	before := shellWindows()
	explorer := func() *exec.Cmd {
		cmd := exec.Command("explorer")
		cmd.SysProcAttr = &syscall.SysProcAttr{CmdLine: line}
		return cmd
	}
	cmd := explorer()
	detach(cmd)
	if cmd.Start() != nil {
		cmd = explorer()
		if err := cmd.Start(); err != nil {
			return err
		}
	}
	go cmd.Wait()
	go raiseShellWindow(filepath.Clean(shows), before)
	return nil
}
