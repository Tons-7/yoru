//go:build !windows

package player

const driverVideoHere = false

func listGraphicsCards() []Card { return nil }

func windowsHDR() bool { return false }

func readRTXSwitches(string) (upscale, hdr rtxSwitch) { return }

func fileVersion(string) ([3]int, bool) { return [3]int{}, false }
