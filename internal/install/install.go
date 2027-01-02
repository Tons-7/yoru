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

type Refused struct{ Err error }

func (r Refused) Error() string { return r.Err.Error() }
func (r Refused) Unwrap() error { return r.Err }

var errNoAnswer = errors.New("the new version gave no answer in time")

func judged(err error) error {
	if errors.Is(err, errNoAnswer) || errors.Is(err, os.ErrPermission) {
		return err
	}
	return Refused{err}
}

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

func Install(archive, exe, version string) error { return InstallWhen(archive, exe, version, nil) }

func InstallWhen(archive, exe, version string, ready func() error) error {
	if ready == nil {
		ready = func() error { return nil }
	}
	switch {
	case bundleOf(exe) != "":
		return installBundle(archive, bundleOf(exe), version, ready)
	case System == "darwin":
		return ErrNoApp
	case strings.HasSuffix(archive, ".tar.gz"):
		return installFolder(archive, exe, version, ready)
	}
	names, err := unpack(archive, exe)
	if err != nil {
		return Unpacking{err}
	}
	err = Starts(exe+".new", version)
	if err == nil && slices.Contains(names, filepath.Base(appOf(exe))) {
		err = AppRuns(appOf(exe)+".new", version)
	}
	if err != nil {
		os.Remove(exe + ".new")
		dropNew(exe, names)
		return judged(err)
	}
	return takeIn(exe, names, ready)
}

func takeIn(exe string, names []string, ready func() error) error {
	err := ready()
	if err == nil {
		err = swapAll(exe, names)
	}
	if err != nil {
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
	for _, end := range []string{".old", ".new", moverEnd, otherMoverEnd} {
		os.Remove(exe + end)
	}
	os.Remove(StartsMark(exe))
	beside, _ := os.ReadDir(Root(exe))
	for _, file := range beside {
		if strings.HasPrefix(file.Name(), PackagePrefix) {
			os.Remove(filepath.Join(Root(exe), file.Name()))
		}
	}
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
	_, err := Launch(exe, args)
	return err
}

func Launch(exe string, args []string) (*exec.Cmd, error) {
	app := Relaunch(exe, args)
	err := app.Start()
	if !errors.Is(err, os.ErrPermission) {
		return app, err
	}
	again := Relaunch(exe, args)
	again.SysProcAttr = nil
	return again, again.Start()
}

func leftOutMark(exe string) string { return exe + ".left-out" }

func LeftOut(exe string) string {
	raw, err := os.ReadFile(leftOutMark(exe))
	if err != nil {
		return ""
	}
	os.Remove(leftOutMark(exe))
	return strings.TrimSpace(string(raw))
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
