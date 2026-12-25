//go:build !windows

package shortcut

const HasStartMenu = false

func InStartMenu(string) bool { return false }

func OtherInStartMenu(string) string { return "" }

func SetInStartMenu(string, bool) error { return nil }

func FollowMoveInStartMenu(string) (bool, error) { return false, nil }
