//go:build !windows

package player

import "net"

func listenIPC(socket string) (net.Listener, error) { return net.Listen("unix", socket) }
