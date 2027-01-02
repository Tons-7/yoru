package config

import (
	"path/filepath"
	"runtime"
)

const DesktopName = "yoru-desktop"

const OnPhone = runtime.GOOS == "android"

func Machine() string {
	if OnPhone {
		return "phone"
	}
	return "computer"
}

func DesktopExe(exe string) string {
	return filepath.Join(filepath.Dir(exe), ExeName(DesktopName))
}

func HasDesktop(exe string) bool { return exe != "" && exists(DesktopExe(exe)) }
