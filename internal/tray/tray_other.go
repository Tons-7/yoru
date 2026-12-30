//go:build !windows

package tray

const Available = false

type Tray struct{}

func Start(Options) (*Tray, error) { return &Tray{}, nil }

func (*Tray) Close() {}

func Shown() bool { return false }
