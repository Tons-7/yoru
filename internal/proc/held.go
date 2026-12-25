package proc

import "errors"

var ErrHeld = errors.New("another program holds the lock")
