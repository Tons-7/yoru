package bt

import (
	requestStrategy "yoru/internal/bt/internal/request-strategy"
)

type clientPieceRequestOrder map[*Torrent]*requestStrategy.PieceRequestOrder
