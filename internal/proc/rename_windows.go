package proc

import (
	"errors"
	"os"
	"time"

	"golang.org/x/sys/windows"
)

var renamePatience = 2 * time.Second

func Rename(from, to string) error {
	for end := time.Now().Add(renamePatience); ; time.Sleep(100 * time.Millisecond) {
		err := os.Rename(from, to)
		held := errors.Is(err, windows.ERROR_SHARING_VIOLATION) || errors.Is(err, windows.ERROR_ACCESS_DENIED)
		if !held || time.Now().After(end) {
			return err
		}
	}
}
