package requestStrategy

import (
	"testing"
	"unique"

	"yoru/internal/bt/metainfo"
)

func benchmarkPieceRequestOrder[B Btree](
	b *testing.B,
	newBtree func() B,
	numPieces int,
) {
	b.ReportAllocs()
	zeroHashHandle := unique.Make(metainfo.Hash{})
	for b.Loop() {
		pro := NewPieceOrder(newBtree(), numPieces)
		state := PieceRequestOrderState{}
		doPieces := func(m func(PieceRequestOrderKey) bool) {
			for i := range numPieces {
				key := PieceRequestOrderKey{
					Index:    i,
					InfoHash: zeroHashHandle,
				}
				m(key)
			}
		}
		doPieces(func(key PieceRequestOrderKey) bool {
			return !pro.Add(key, state).Ok
		})
		state.Availability++
		doPieces(func(key PieceRequestOrderKey) bool {
			pro.Update(key, state)
			return true
		})
		pro.tree.Scan(func(item PieceRequestOrderItem) bool {
			return true
		})
		doPieces(func(key PieceRequestOrderKey) bool {
			state.Priority = piecePriority(key.Index / 4)
			pro.Update(key, state)
			return true
		})
		pro.tree.Scan(func(item PieceRequestOrderItem) bool {
			return item.Key.Index < 1000
		})
		state.Priority = 0
		state.Availability++
		doPieces(func(key PieceRequestOrderKey) bool {
			pro.Update(key, state)
			return true
		})
		pro.tree.Scan(func(item PieceRequestOrderItem) bool {
			return item.Key.Index < 1000
		})
		state.Availability--
		doPieces(func(key PieceRequestOrderKey) bool {
			pro.Update(key, state)
			return true
		})
		doPieces(pro.Delete)
		if pro.Len() != 0 {
			b.FailNow()
		}
	}
}

func BenchmarkPieceRequestOrder(b *testing.B) {
	const numPieces = 2000
	benchmarkPieceRequestOrder(b, NewAjwernerBtree, numPieces)
}
