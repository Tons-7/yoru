//go:build !windows

package bt

import "syscall"

const errFamilyUnsupported = syscall.EAFNOSUPPORT

func addrTakenOS(error) bool { return false }
