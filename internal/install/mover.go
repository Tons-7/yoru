package install

import (
	"errors"
	"io/fs"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"time"

	"yoru/internal/config"
	"yoru/internal/proc"
)

const (
	PackagePrefix = ".yoru-package-"
	moverEnd      = ".failed"
	otherMoverEnd = ".mover"
)

const Quiet = "YORU_MOVER_WATCHES"

const InUse = 75

func GaveWay(app *exec.Cmd) bool {
	return app.ProcessState != nil && app.ProcessState.ExitCode() == InUse
}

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
	if err := os.Remove(mover); err != nil && !errors.Is(err, fs.ErrNotExist) {
		mover = exe + otherMoverEnd
		os.Remove(mover)
	}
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

func SetMoverAside(exe string) error {
	os.Remove(exe + moverEnd)
	return proc.Rename(exe+".old", exe+moverEnd)
}

func DropMover(exe string) {
	os.Remove(exe + moverEnd)
	os.Remove(exe + otherMoverEnd)
}

func Discard(exe string) {
	if bundle := bundleOf(exe); bundle != "" {
		os.RemoveAll(bundle)
	}
}

func firstStartMark() string { return filepath.Join(config.DefaultDataDir(), "first-start") }

func AwaitFirstStart(version string) error {
	return os.WriteFile(firstStartMark(), []byte(version), 0o600)
}

func FirstStartWaits() bool {
	_, err := os.Stat(firstStartMark())
	return err == nil
}

func FirstStartDone() { os.Remove(firstStartMark()) }

func movedMark() string { return filepath.Join(config.DefaultDataDir(), "moved-from") }

func NoteMoved(folder string) error { return os.WriteFile(movedMark(), []byte(folder), 0o600) }

func ForgetMoved() { os.Remove(movedMark()) }

func MovedFrom() string {
	raw, err := os.ReadFile(movedMark())
	if err != nil {
		return ""
	}
	ForgetMoved()
	return strings.TrimSpace(string(raw))
}

func Served(app *exec.Cmd, within time.Duration) (served, gone bool) {
	ended := make(chan struct{})
	go func() {
		app.Wait()
		close(ended)
	}()
	tick := time.NewTicker(250 * time.Millisecond)
	defer tick.Stop()
	late := time.After(within)
	for {
		select {
		case <-tick.C:
			if !FirstStartWaits() {
				return true, false
			}
		case <-ended:
			waits := FirstStartWaits()
			return !waits, waits
		case <-late:
			return false, false
		}
	}
}
