package shortcut

import (
	"errors"
	"io/fs"
	"os"
)

const TrayArg = "--tray"

func OtherAtSignIn(exe string) string { return otherIn(registered(), exe) }

func otherIn(entry, exe string) string { return otherCopy(entryExe(entry), exe) }

func otherCopy(other, exe string) string {
	if other == "" {
		return ""
	}
	there, err := os.Stat(other)
	if err != nil {
		return ""
	}
	if here, err := os.Stat(exe); err == nil && os.SameFile(there, here) {
		return ""
	}
	return other
}

func stale(exe string) bool {
	if exe == "" {
		return false
	}
	_, err := os.Stat(exe)
	return errors.Is(err, fs.ErrNotExist)
}
