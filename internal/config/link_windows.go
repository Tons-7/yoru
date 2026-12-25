package config

import (
	"os/exec"
	"path/filepath"
	"strings"
	"sync"
	"time"
	"unsafe"

	"golang.org/x/sys/windows"
)

var assocQueryString = windows.NewLazySystemDLL("shlwapi.dll").NewProc("AssocQueryStringW")

const (
	assocIsProtocol = 0x1000
	assocExecutable = 2
)

func OpenLink(url string) error {
	front, _, _ := getForegroundWindow.Call()
	browser := defaultBrowser()
	before := browserWindows(browser, front)
	opener := func() *exec.Cmd { return exec.Command("rundll32", "url.dll,FileProtocolHandler", url) }
	cmd := opener()
	detach(cmd)
	if cmd.Start() != nil {
		cmd = opener()
		if err := cmd.Start(); err != nil {
			return err
		}
	}
	go cmd.Wait()
	go raiseBrowser(browser, front, before)
	return nil
}

func defaultBrowser() string {
	scheme, err := windows.UTF16PtrFromString("https")
	if err != nil {
		return ""
	}
	var path [1024]uint16
	size := uint32(len(path))
	if failed, _, _ := assocQueryString.Call(assocIsProtocol, assocExecutable, uintptr(unsafe.Pointer(scheme)), 0,
		uintptr(unsafe.Pointer(&path[0])), uintptr(unsafe.Pointer(&size))); failed != 0 {
		return ""
	}
	return filepath.Base(windows.UTF16ToString(path[:]))
}

var (
	titledMu    sync.Mutex
	titledFound []shellWindow
	titledEnum  = windows.NewCallback(func(hwnd, _ uintptr) uintptr {
		if visible, _, _ := isWindowVisible.Call(hwnd); visible == 0 {
			return 1
		}
		var title [512]uint16
		if n, _, _ := getWindowText.Call(hwnd, uintptr(unsafe.Pointer(&title[0])), uintptr(len(title))); n > 0 {
			titledFound = append(titledFound, shellWindow{hwnd, windows.UTF16ToString(title[:n])})
		}
		return 1
	})
)

func browserWindows(browser string, except uintptr) []shellWindow {
	if browser == "" {
		return nil
	}
	titledMu.Lock()
	titledFound = nil
	enumWindows.Call(titledEnum, 0)
	all := titledFound
	titledMu.Unlock()

	mine := ownerOf(except)
	programs := map[uint32]bool{}
	var out []shellWindow
	for _, w := range all {
		pid := ownerOf(w.hwnd)
		if pid == 0 || pid == mine {
			continue
		}
		is, asked := programs[pid]
		if !asked {
			is = strings.EqualFold(programOf(pid), browser)
			programs[pid] = is
		}
		if is {
			out = append(out, w)
		}
	}
	return out
}

func ownerOf(hwnd uintptr) uint32 {
	var pid uint32
	if hwnd != 0 {
		getWindowThreadPID.Call(hwnd, uintptr(unsafe.Pointer(&pid)))
	}
	return pid
}

func programOf(pid uint32) string {
	process, err := windows.OpenProcess(windows.PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
	if err != nil {
		return ""
	}
	defer windows.CloseHandle(process)
	var path [1024]uint16
	size := uint32(len(path))
	if windows.QueryFullProcessImageName(process, 0, &path[0], &size) != nil {
		return ""
	}
	return filepath.Base(windows.UTF16ToString(path[:size]))
}

func raiseBrowser(browser string, front uintptr, before []shellWindow) {
	for try := range 50 {
		time.Sleep(100 * time.Millisecond)
		if now, _, _ := getForegroundWindow.Call(); now != 0 && now != front {
			return
		}
		if w := showsTheLink(before, browserWindows(browser, front), try); w != 0 {
			forceFront(w)
			return
		}
	}
}

func showsTheLink(before, now []shellWindow, try int) uintptr {
	titles := map[uintptr]string{}
	for _, w := range before {
		titles[w.hwnd] = w.title
	}
	changed := uintptr(0)
	for _, w := range now {
		title, old := titles[w.hwnd]
		if !old {
			return w.hwnd
		}
		if title != w.title && (w.hwnd == before[0].hwnd || changed == 0 && try >= 5) {
			changed = w.hwnd
		}
	}
	if changed != 0 {
		return changed
	}
	if try >= 20 && len(now) > 0 {
		return now[0].hwnd
	}
	return 0
}
