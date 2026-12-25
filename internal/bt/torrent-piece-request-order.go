package bt

import (
	"fmt"

	"github.com/RoaringBitmap/roaring/v2"
	g "github.com/anacrolix/generics"
	"yoru/internal/bt/internal/amortize"
	"yoru/internal/bt/internal/check"
	requestStrategy "yoru/internal/bt/internal/request-strategy"
)

func (t *Torrent) updatePieceRequestOrderPiece(pieceIndex int) {
	pro := t.getPieceRequestOrder()
	if pro == nil {
		return
	}
	key := t.pieceRequestOrderKey(pieceIndex)
	if t.ignorePieceForRequests(pieceIndex) {
		pro.Delete(key)
	} else {
		pro.Add(key, t.requestStrategyPieceOrderState(pieceIndex))
	}
}

func (t *Torrent) deletePieceRequestOrder() {
	delete(t.cl.pieceRequestOrder, t)
}

func (t *Torrent) initPieceRequestOrder() {
	if t.storage == nil {
		return
	}
	g.MakeMapIfNil(&t.cl.pieceRequestOrder)
	g.MapMustAssignNew(
		t.cl.pieceRequestOrder, t,
		requestStrategy.NewPieceOrder(requestStrategy.NewAjwernerBtree(), t.numPieces()))
}

func (t *Torrent) addRequestOrderPiece(i int) {
	if t.storage == nil {
		return
	}
	if !t.ignorePieceForRequests(i) {
		t.getPieceRequestOrder().Add(t.pieceRequestOrderKey(i), t.requestStrategyPieceOrderState(i))
	}
}

func (t *Torrent) getPieceRequestOrder() *requestStrategy.PieceRequestOrder {
	return t.cl.pieceRequestOrder[t]
}

func (t *Torrent) checkPendingPiecesMatchesRequestOrder() {
	if !check.Enabled() || t.dataDownloadDisallowed.IsSet() || !amortize.Try() {
		return
	}
	short := *t.canonicalShortInfohash()
	var proBitmap roaring.Bitmap
	for item := range t.getPieceRequestOrder().Iter {
		if item.Key.InfoHash.Value() != short {
			continue
		}
		if item.State.Priority == PiecePriorityNone {
			continue
		}
		if t.ignorePieceForRequests(item.Key.Index) {
			continue
		}
		proBitmap.Add(uint32(item.Key.Index))
	}
	pending := t._pendingPieces.Clone()
	for i := range t._pendingPieces.Iterate {
		if !t.piece(int(i)).haveHash() {
			pending.Remove(i)
		}
	}
	if !proBitmap.Equals(pending) {
		intersection := roaring.And(&proBitmap, pending)
		exclPro := roaring.AndNot(&proBitmap, intersection)
		exclPending := roaring.AndNot(pending, intersection)
		panic(fmt.Sprintf("piece request order has %v and pending pieces has %v", exclPro.String(), exclPending.String()))
	}
}
