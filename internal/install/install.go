package install

import (
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"slices"
	"strconv"
	"strings"
	"time"

	"yoru/internal/config"
	"yoru/internal/proc"
)

var (
	System = runtime.GOOS
	chip   = runtime.GOARCH
)

var (
	folderParts = []string{"lib", "licenses"}
	fileParts   = []string{config.DesktopName, "install.sh", "uninstall.sh", "README.txt", "icon-192.png", "icon-512.png"}
)

var ErrNoApp = errors.New("this copy of Yoru is not in an app")

type Unpacking struct{ error }

func (u Unpacking) Unwrap() error { return u.error }

func PackageName(version string) string {
	switch {
	case System == "windows":
		return fmt.Sprintf("%s-%s.zip", config.Name, version)
	case System == "darwin":
		return "Yoru-native-mac-" + chip + ".zip"
	case System == "linux" && chip == "amd64":
		return "yoru-native-linux-x86_64.tar.gz"
	}
	return fmt.Sprintf("%s-%s-%s-%s.zip", config.Name, version, System, chip)
}

func bundleOf(exe string) string {
	dir := filepath.Dir(exe)
	if System != "darwin" || !strings.HasSuffix(filepath.ToSlash(dir), ".app/Contents/MacOS") {
		return ""
	}
	return filepath.Dir(filepath.Dir(dir))
}

func Root(exe string) string {
	if bundle := bundleOf(exe); bundle != "" {
		return filepath.Dir(bundle)
	}
	return filepath.Dir(exe)
}

func Install(archive, exe, version string) error {
	switch {
	case bundleOf(exe) != "":
		return installBundle(archive, bundleOf(exe), version)
	case System == "darwin":
		return ErrNoApp
	case strings.HasSuffix(archive, ".tar.gz"):
		return installFolder(archive, exe, version)
	}
	names, err := unpack(archive, exe)
	if err != nil {
		return Unpacking{err}
	}
	if err := Starts(exe+".new", version); err != nil {
		os.Remove(exe + ".new")
		dropNew(exe, names)
		return Unpacking{err}
	}
	return takeIn(exe, names)
}

func takeIn(exe string, names []string) error {
	if err := swapAll(exe, names); err != nil {
		os.Remove(exe + ".new")
		dropNew(exe, names)
		return err
	}
	return nil
}

func HasPrevious(exe string) bool {
	if bundle := bundleOf(exe); bundle != "" && isFolder(asideOf(bundle)) {
		return true
	}
	_, err := os.Stat(exe + ".old")
	return err == nil
}

func Rollback(exe string) error {
	if bundle := bundleOf(exe); bundle != "" && isFolder(asideOf(bundle)) {
		return restoreBundle(bundle)
	}
	old := exe + ".old"
	if _, err := os.Stat(old); err != nil {
		return err
	}
	failed := exe + ".failed"
	if err := os.Remove(failed); err != nil && !errors.Is(err, os.ErrNotExist) {
		failed = exe + ".new"
		os.Remove(failed)
	}
	if err := proc.Rename(exe, failed); err != nil && !errors.Is(err, os.ErrNotExist) {
		return err
	}
	if err := proc.Rename(old, exe); err != nil {
		proc.Rename(failed, exe)
		return err
	}
	os.Remove(StartsMark(exe))
	Settle(exe)
	return nil
}

func Cleanup(exe string) {
	for _, end := range []string{".old", ".new", ".failed"} {
		os.Remove(exe + end)
	}
	os.Remove(StartsMark(exe))
	cleanPair(exe)
	if bundle := bundleOf(exe); bundle != "" {
		os.RemoveAll(asideOf(bundle))
	}
	if System != "windows" {
		os.RemoveAll(stagingOf(Root(exe)))
	}
}

func StartsMark(exe string) string { return exe + ".starts" }

func FailedMark(exe string) string { return exe + ".failed-version" }

func RememberFailed(exe, version string) {
	os.WriteFile(FailedMark(exe), []byte(version), 0o644)
}

func Relaunch(exe string, args []string) *exec.Cmd {
	cmd := exec.Command(exe, args...)
	cmd.Dir = filepath.Dir(exe)
	cmd.Stdout, cmd.Stderr = os.Stdout, os.Stderr
	config.Detach(cmd)
	return cmd
}

func Start(exe string, args []string) error {
	err := Relaunch(exe, args).Start()
	if !errors.Is(err, os.ErrPermission) {
		return err
	}
	again := Relaunch(exe, args)
	again.SysProcAttr = nil
	return again.Start()
}

func ArgsAfter(pid int, current []string) []string {
	args := slices.DeleteFunc(Carried(current), func(a string) bool { return a == "--tray" })
	return append([]string{"--wait-for", strconv.Itoa(pid)}, args...)
}

func Carried(current []string) []string {
	var args []string
	skip := false
	for _, a := range current {
		switch {
		case skip:
			skip = false
		case a == "--wait-for":
			skip = true
		default:
			args = append(args, a)
		}
	}
	return args
}

func WaitFor(args []string, timeout time.Duration) {
	for i, a := range args {
		if a != "--wait-for" || i+1 >= len(args) {
			continue
		}
		pid, err := strconv.Atoi(args[i+1])
		if err != nil || pid <= 0 {
			return
		}
		deadline := time.Now().Add(timeout)
		for alive(pid) && time.Now().Before(deadline) {
			time.Sleep(200 * time.Millisecond)
		}
		return
	}
}
