//go:build !darwin

package install

import "errors"

func exchange(string, string) error { return errors.ErrUnsupported }
