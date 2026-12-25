//go:build !windows

package config

func WindowInFront(int) bool { return false }

func PlayerRaiser() func(pid int) { return func(int) {} }
