package install

import (
	"errors"
	"io/fs"
	"os"
	"path/filepath"

	"yoru/internal/config"
	"yoru/internal/proc"
)

const moverEnd = ".failed"

func Target(exe, home string) string {
	if System != "darwin" || bundleOf(exe) != "" {
		return exe
	}
	apps := "/Applications"
	if !writable(apps) {
		apps = filepath.Join(home, "Applications")
	}
	return filepath.Join(apps, appName, "Contents", "MacOS", config.Name)
}

func writable(dir string) bool {
	f, err := os.CreateTemp(dir, ".yoru-update-*")
	if err != nil {
		return false
	}
	f.Close()
	return os.Remove(f.Name()) == nil
}

func Version(exe string) string {
	if !hasApp(exe) {
		return ""
	}
	said, _ := appVersion(appOf(exe))
	return said
}

func appOf(exe string) string {
	return filepath.Join(filepath.Dir(exe), config.DesktopName+filepath.Ext(exe))
}

func hasApp(exe string) bool { return stampOf(appOf(exe)) != "" }

func PutBack(exe string) (bool, error) {
	old := exe + ".old"
	if _, err := os.Stat(old); errors.Is(err, fs.ErrNotExist) {
		return false, nil
	}
	mover := exe + moverEnd
	os.Remove(mover)
	if err := proc.Rename(exe, mover); err != nil {
		return false, err
	}
	if err := proc.Rename(old, exe); err != nil {
		return false, errors.Join(err, proc.Rename(mover, exe))
	}
	if bundleOf(exe) != "" {
		os.Remove(mover)
	}
	return true, nil
}

func TakeThePlace(exe string) error {
	mover := exe + moverEnd
	if _, err := os.Stat(mover); errors.Is(err, fs.ErrNotExist) {
		return nil
	}
	return proc.Rename(mover, exe)
}

func FailedBefore(exe, version string) bool {
	raw, err := os.ReadFile(FailedMark(exe))
	return err == nil && string(raw) == version
}
