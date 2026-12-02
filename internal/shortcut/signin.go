package shortcut

import (
	"errors"
	"io/fs"
	"os"
)

const TrayArg = "--tray"

func stale(exe string) bool {
	if exe == "" {
		return false
	}
	_, err := os.Stat(exe)
	return errors.Is(err, fs.ErrNotExist)
}
