package bt

import (
	pp "yoru/internal/bt/peer_protocol"
)

type Callbacks struct {
	CompletedHandshake           func(*PeerConn, InfoHash)
	ReadExtendedHandshake        func(*PeerConn, *pp.ExtendedHandshakeMessage)
	PeerConnClosed               func(*PeerConn)
	PeerConnReadExtensionMessage []func(PeerConnReadExtensionMessageEvent)

	ReceivedUsefulData []func(ReceivedUsefulDataEvent)
	DeletedRequest     []func(PeerRequestEvent)
	SentRequest        []func(PeerRequestEvent)
	PeerConnAdded      []func(*PeerConn)

	StatusUpdated []func(StatusUpdatedEvent)
}

type ReceivedUsefulDataEvent struct {
	Peer    *Peer
	Message *pp.Message
}

type PeerRequestEvent struct {
	Peer *Peer
	Request
}

type PeerConnReadExtensionMessageEvent struct {
	PeerConn        *PeerConn
	ExtensionNumber pp.ExtensionNumber
	Payload         []byte
}

type StatusUpdatedEvent struct {
	Event    StatusEvent `json:"event"`
	Error    error       `json:"error"`
	PeerId   PeerID      `json:"peer_id"`
	Url      string      `json:"url"`
	InfoHash string      `json:"info_hash"`
}

type StatusEvent string

const (
	PeerConnected    StatusEvent = "peer_connected"
	PeerDisconnected StatusEvent = "peer_disconnected"
)
