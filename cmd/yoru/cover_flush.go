//go:build yorucover

package main

import (
	"fmt"
	"os"
	"path/filepath"
	"runtime/coverage"
	"time"
)

func init() {
	dir := os.Getenv("GOCOVERDIR")
	if dir == "" {
		return
	}
	asked := filepath.Join(dir, fmt.Sprintf("flush-%d", os.Getpid()))
	go func() {
		for range time.Tick(200 * time.Millisecond) {
			if _, err := os.Stat(asked); err != nil {
				continue
			}
			if err := coverage.WriteCountersDir(dir); err != nil {
				fmt.Fprintln(os.Stderr, "coverage:", err)
			}
			os.Remove(asked)
		}
	}()
}
