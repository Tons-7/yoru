package peer_protocol

import (
	"bytes"
	"context"
	"net"
	"testing"
	"time"

	"github.com/stretchr/testify/assert"
	"github.com/stretchr/testify/require"

	"yoru/internal/bt/metainfo"
)

func TestHashMessagesRoundTrip(t *testing.T) {
	root := [32]byte{1, 2, 3}
	for _, m := range []Message{
		{Type: HashRequest, PiecesRoot: root, BaseLayer: 1, Index: 2, Length: 4, ProofLayers: 3},
		{Type: HashReject, PiecesRoot: root, BaseLayer: 1, Index: 2, Length: 4, ProofLayers: 3},
		{Type: Hashes, PiecesRoot: root, BaseLayer: 1, Index: 2, Length: 2, ProofLayers: 0, Hashes: [][32]byte{{4}, {5}}},
	} {
		b, err := m.MarshalBinary()
		require.NoError(t, err)
		var got Message
		require.NoError(t, got.UnmarshalBinary(b), "%v", m)
		assert.Equal(t, m, got)
	}

	b, err := (Message{Type: Hashes, PiecesRoot: root, Length: 2, Hashes: [][32]byte{{4}, {5}}}).MarshalBinary()
	require.NoError(t, err)
	b = b[:len(b)-7]
	b[3] -= 7
	assert.Error(t, new(Message).UnmarshalBinary(b), "a hash cut short")
}

func handshakes(t *testing.T, incoming func(metainfo.Hash) bool, raw []byte) (in, out HandshakeResult, inErr, outErr error) {
	a, b := net.Pipe()
	defer a.Close()
	defer b.Close()
	ctx, cancel := context.WithTimeout(t.Context(), 5*time.Second)
	defer cancel()
	done := make(chan struct{})
	go func() {
		defer close(done)
		in, inErr = Handshake(ctx, b, nil, [20]byte{'i'}, NewPeerExtensionBytes(ExtensionBitFast), incoming)
		b.Close()
	}()
	if raw != nil {
		_, outErr = a.Write(raw)
		a.Close()
	} else {
		ih := metainfo.Hash{7}
		out, outErr = Handshake(ctx, a, &ih, [20]byte{'o'}, NewPeerExtensionBytes(ExtensionBitLtep), nil)
	}
	<-done
	return
}

func TestHandshakeBothWays(t *testing.T) {
	in, out, inErr, outErr := handshakes(t, func(ih metainfo.Hash) bool { return ih == metainfo.Hash{7} }, nil)
	require.NoError(t, inErr)
	require.NoError(t, outErr)
	assert.Equal(t, metainfo.Hash{7}, in.Hash)
	assert.Equal(t, metainfo.Hash{7}, out.Hash)
	assert.Equal(t, byte('o'), in.PeerID[0])
	assert.Equal(t, byte('i'), out.PeerID[0])
	assert.True(t, in.GetBit(ExtensionBitLtep))
	assert.True(t, out.GetBit(ExtensionBitFast))

	_, _, inErr, outErr = handshakes(t, func(metainfo.Hash) bool { return false }, nil)
	assert.ErrorIs(t, inErr, ErrNotServed)
	assert.Error(t, outErr, "the answer for a torrent that isn't loaded must not be completed")

	wrong := bytes.Repeat([]byte{19}, 68)
	_, _, inErr, _ = handshakes(t, nil, wrong)
	assert.ErrorContains(t, inErr, "protocol string")
}
