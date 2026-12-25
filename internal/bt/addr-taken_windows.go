package bt

import (
	"errors"

	"golang.org/x/sys/windows"
)

const errFamilyUnsupported = windows.WSAEAFNOSUPPORT

func addrTakenOS(err error) bool {
	return errors.Is(err, windows.WSAEADDRINUSE) || errors.Is(err, windows.WSAEACCES)
}
