package tray

import (
	"runtime"
	"testing"
	"time"
	"unsafe"
)

func TestNotifyIconDataIsTheSizeWindowsReads(t *testing.T) {
	want := map[string]uintptr{"amd64": 976, "arm64": 976, "386": 956}[runtime.GOARCH]
	if got := unsafe.Sizeof(notifyIconData{}); want != 0 && got != want {
		t.Errorf("NOTIFYICONDATAW is %d bytes, want %d", got, want)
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
