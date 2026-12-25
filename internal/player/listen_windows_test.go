package player

import (
	"net"

	"github.com/Microsoft/go-winio"
)

func listenIPC(socket string) (net.Listener, error) { return winio.ListenPipe(socket, nil) }
