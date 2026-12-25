//go:build !windows

package proc

import "os"

func Rename(from, to string) error { return os.Rename(from, to) }
