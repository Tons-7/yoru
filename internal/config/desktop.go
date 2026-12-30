package config

import "path/filepath"

const DesktopName = "yoru-desktop"

func DesktopExe(exe string) string {
	return filepath.Join(filepath.Dir(exe), ExeName(DesktopName))
}

func HasDesktop(exe string) bool { return exe != "" && exists(DesktopExe(exe)) }
