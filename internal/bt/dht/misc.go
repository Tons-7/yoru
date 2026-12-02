package dht

import (
	"yoru/internal/bt/dht/int160"
	"yoru/internal/bt/dht/krpc"
	"yoru/internal/bt/dht/types"
)

type addrMaybeId = types.AddrMaybeId

func randomIdInBucket(rootId int160.T, bucketIndex int) int160.T {
	id := int160.FromByteArray(krpc.RandomNodeID())
	for i := range bucketIndex {
		id.SetBit(i, rootId.GetBit(i))
	}
	id.SetBit(bucketIndex, !rootId.GetBit(bucketIndex))
	return id
}
