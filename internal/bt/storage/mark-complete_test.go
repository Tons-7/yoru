package storage_test

import (
	"testing"

	g "github.com/anacrolix/generics"

	"yoru/internal/bt/storage"
)

func BenchmarkMarkComplete(b *testing.B) {
	bench := func(b *testing.B, ci storage.ClientImpl) {
		benchPieceMarkComplete(b, ci, DefaultPieceSize, DefaultNumPieces, 0)
	}
	b.Run("File", func(b *testing.B) {
		ci := storage.NewFileOpts(storage.NewFileClientOpts{
			ClientBaseDir: b.TempDir(),
			UsePartFiles:  g.Some(false),
		})
		b.Cleanup(func() { ci.Close() })
		bench(b, ci)
	})
}
