package config

import "time"

func WindowInFront(pid int) bool {
	front, _, _ := getForegroundWindow.Call()
	return front != 0 && ownerOf(front) == uint32(pid)
}

func PlayerRaiser() func(pid int) {
	front, _, _ := getForegroundWindow.Call()
	return func(pid int) {
		go func() {
			for range 100 {
				time.Sleep(100 * time.Millisecond)
				now, _, _ := getForegroundWindow.Call()
				opened := windowOf(pid)
				raise, done := playerTurn(front, now, opened)
				if raise {
					forceFront(opened)
				}
				if done {
					return
				}
			}
		}()
	}
}

func playerTurn(before, now, opened uintptr) (raise, done bool) {
	if now != 0 && now != before {
		return false, true
	}
	return opened != 0, opened != 0
}
