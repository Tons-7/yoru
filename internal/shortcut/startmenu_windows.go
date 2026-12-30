package shortcut

import (
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"runtime"
	"syscall"
	"unsafe"

	"golang.org/x/sys/windows"

	"yoru/internal/config"
)

const HasStartMenu = true

var programsDir = func() (string, error) { return windows.KnownFolderPath(windows.FOLDERID_Programs, 0) }

var (
	coCreateInstance = windows.NewLazySystemDLL("ole32.dll").NewProc("CoCreateInstance")

	clsidShellLink = windows.GUID{Data1: 0x00021401, Data4: [8]byte{0xC0, 0, 0, 0, 0, 0, 0, 0x46}}
	iidShellLink   = windows.GUID{Data1: 0x000214F9, Data4: [8]byte{0xC0, 0, 0, 0, 0, 0, 0, 0x46}}
	iidPersistFile = windows.GUID{Data1: 0x0000010B, Data4: [8]byte{0xC0, 0, 0, 0, 0, 0, 0, 0x46}}
)

const (
	clsctxInprocServer = 0x1

	vtQueryInterface   = 0
	vtRelease          = 2
	vtLoad             = 5
	vtSave             = 6
	vtGetPath          = 3
	vtSetWorkingFolder = 9
	vtSetPath          = 20
)

type comObject struct{ vtbl *[21]uintptr }

//go:uintptrescapes
func (o *comObject) call(slot int, args ...uintptr) error {
	r, _, _ := syscall.SyscallN(o.vtbl[slot], append([]uintptr{uintptr(unsafe.Pointer(o))}, args...)...)
	if int32(r) < 0 {
		return syscall.Errno(uint32(r))
	}
	return nil
}

func (o *comObject) release() { syscall.SyscallN(o.vtbl[vtRelease], uintptr(unsafe.Pointer(o))) }

func withLink(do func(link, file *comObject) error) error {
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()
	if err := windows.CoInitializeEx(0, windows.COINIT_APARTMENTTHREADED); err != nil && err != syscall.Errno(1) {
		return err
	}
	defer windows.CoUninitialize()
	var link, file *comObject
	hr, _, _ := coCreateInstance.Call(uintptr(unsafe.Pointer(&clsidShellLink)), 0, clsctxInprocServer,
		uintptr(unsafe.Pointer(&iidShellLink)), uintptr(unsafe.Pointer(&link)))
	if int32(hr) < 0 || link == nil {
		return syscall.Errno(uint32(hr))
	}
	defer link.release()
	if err := link.call(vtQueryInterface, uintptr(unsafe.Pointer(&iidPersistFile)), uintptr(unsafe.Pointer(&file))); err != nil {
		return err
	}
	defer file.release()
	return do(link, file)
}

func writeLink(path, exe string) error {
	at, err := windows.UTF16PtrFromString(path)
	if err != nil {
		return err
	}
	target, err := windows.UTF16PtrFromString(exe)
	if err != nil {
		return err
	}
	folder, err := windows.UTF16PtrFromString(filepath.Dir(exe))
	if err != nil {
		return err
	}
	return withLink(func(link, file *comObject) error {
		if err := link.call(vtSetPath, uintptr(unsafe.Pointer(target))); err != nil {
			return err
		}
		if err := link.call(vtSetWorkingFolder, uintptr(unsafe.Pointer(folder))); err != nil {
			return err
		}
		return file.call(vtSave, uintptr(unsafe.Pointer(at)), 1)
	})
}

func readLink(path string) (string, error) {
	at, err := windows.UTF16PtrFromString(path)
	if err != nil {
		return "", err
	}
	var target [1024]uint16
	err = withLink(func(link, file *comObject) error {
		if err := file.call(vtLoad, uintptr(unsafe.Pointer(at)), 0); err != nil {
			return err
		}
		return link.call(vtGetPath, uintptr(unsafe.Pointer(&target[0])), uintptr(len(target)), 0, 0)
	})
	return windows.UTF16ToString(target[:]), err
}

func startMenuLink() (string, error) {
	dir, err := programsDir()
	return filepath.Join(dir, "Yoru.lnk"), err
}

func inStartMenu() (path, exe string) {
	path, err := startMenuLink()
	if err != nil {
		return "", ""
	}
	if _, err := os.Stat(path); err != nil {
		return path, ""
	}
	exe, _ = readLink(path)
	return path, exe
}

func opened(exe string) string {
	if config.HasDesktop(exe) {
		return config.DesktopExe(exe)
	}
	return exe
}

func ours(there, exe string) bool {
	return there != "" && !stale(there) && (otherCopy(there, exe) == "" || otherCopy(there, config.DesktopExe(exe)) == "")
}

func InStartMenu(exe string) bool {
	_, there := inStartMenu()
	return ours(there, exe)
}

func OtherInStartMenu(exe string) string {
	_, there := inStartMenu()
	if ours(there, exe) {
		return ""
	}
	return otherCopy(there, exe)
}

func SetInStartMenu(exe string, on bool) error {
	path, err := startMenuLink()
	if err != nil {
		return err
	}
	if on {
		return writeLink(path, opened(exe))
	}
	if !InStartMenu(exe) {
		if _, there := inStartMenu(); !stale(there) {
			return nil
		}
	}
	if err := os.Remove(path); !errors.Is(err, fs.ErrNotExist) {
		return err
	}
	return nil
}

func FollowMoveInStartMenu(exe string) (bool, error) {
	path, there := inStartMenu()
	if !stale(there) && !(ours(there, exe) && otherCopy(there, opened(exe)) != "") {
		return false, nil
	}
	return true, writeLink(path, opened(exe))
}
