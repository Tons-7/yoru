package indexed

import (
	g "github.com/anacrolix/generics"
	"github.com/anacrolix/missinggo/v2/panicif"
)

type triggerFunc[R any] func(old, new g.Option[R])

type CompareFunc[T any] func(a, b T) int

type Pair[K, V any] struct {
	Left  K
	Right V
}

func NewPair[K, V any](left K, right V) Pair[K, V] {
	return Pair[K, V]{Left: left, Right: right}
}

func (me Pair[K, V]) Flip() Pair[V, K] {
	return Pair[V, K]{Left: me.Right, Right: me.Left}
}

func pairMapRight[K, V any](me Pair[K, V]) V {
	return me.Right
}

func mapOption[T, U any](f func(T) U, in g.Option[T]) (out g.Option[U]) {
	if in.Ok {
		out = g.Some(f(in.Value))
	}
	return
}

func NewFullIndex[R comparable](from tableInterface[R], cmpFunc CompareFunc[R], minRecord R) (index Index[R]) {
	return NewFullMappedIndex(
		from,
		cmpFunc,
		func(r R) R { return r },
		minRecord,
	)
}

func NewFullMappedIndex[F, T comparable](
	from tableInterface[F],
	cmpFunc CompareFunc[T],
	mapFunc func(F) T,
	minRecord T,
) Index[T] {
	var index *table[T]
	g.InitNew(&index)
	index.Init(cmpFunc)
	index.SetMinRecord(minRecord)
	from.addIndex(
		index,
		func(old, new g.Option[F]) {
			index.Change(mapOption(mapFunc, old), mapOption(mapFunc, new))
			panicif.NotEq(from.Len(), index.Len())
		},
	)
	return index
}

func (me *table[R]) addIndex(index genericRelation, trigger triggerFunc[R]) {
	me.indexes = append(me.indexes, index)
	me.indexTriggers = append(me.indexTriggers, trigger)
}
