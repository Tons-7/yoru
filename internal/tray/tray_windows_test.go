package tray

import (
	"runtime"
	"testing"
	"time"
	"unsafe"

	"golang.org/x/sys/windows"
)

func TestNotifyIconDataIsTheSizeWindowsReads(t *testing.T) {
	want := map[string]uintptr{"amd64": 976, "arm64": 976, "386": 956}[runtime.GOARCH]
	if got := unsafe.Sizeof(notifyIconData{}); want != 0 && got != want {
		t.Errorf("NOTIFYICONDATAW is %d bytes, want %d", got, want)
	}
}

func TestTheIconIsLoadedAgainWhenTheTaskbarChanges(t *testing.T) {
	if iconSize() == 0 {
		t.Error("no size for the tray icon")
	}
	was, message := loadAppIcon, taskbarCreated
	t.Cleanup(func() {
		loadAppIcon = was
		mu.Lock()
		current, taskbarCreated = nil, message
		mu.Unlock()
		shown.Store(false)
	})
	loads := 0
	loadAppIcon = func() windows.Handle { loads++; return 0 }
	r := &running{}
	mu.Lock()
	current, taskbarCreated = r, wmApp+2
	mu.Unlock()
	wndProc(0, wmApp+2, 0, 0)
	if loads != 1 {
		t.Errorf("the icon was loaded %d times after the taskbar changed, want once", loads)
	}
}

func TestAHiddenTrayStillHearsTheSessionEnd(t *testing.T) {
	for range 2 {
		ended := make(chan struct{}, 1)
		icon, err := Start(Options{Tip: "Yoru test", Hidden: true, Open: func() {}, Exit: func() {},
			Ending: func() { ended <- struct{}{} }})
		if err != nil {
			t.Fatal(err)
		}
		if Shown() {
			t.Error("a hidden tray put an icon up")
		}
		postMessage.Call(uintptr(icon.hwnd), wmEndSession, 1, 0)
		select {
		case <-ended:
		case <-time.After(5 * time.Second):
			t.Fatal("the end of the session was not heard")
		}
		ending.Store(false)
		icon.Close()
		select {
		case <-icon.done:
		default:
			t.Error("the window's thread kept running after Close")
		}
		mu.Lock()
		left := current
		mu.Unlock()
		if left != nil {
			t.Error("the closed tray is still the current one")
		}
	}
}
