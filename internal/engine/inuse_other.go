//go:build !windows

package engine

import (
	"errors"
	"os"
	"syscall"
)

func inUse(error) bool { return false }

func badName(err error) bool {
	return errors.Is(err, syscall.ENAMETOOLONG) || errors.Is(err, syscall.EILSEQ)
}

func tooBig(_ *os.File, _ int64, err error) bool { return errors.Is(err, syscall.EFBIG) }
