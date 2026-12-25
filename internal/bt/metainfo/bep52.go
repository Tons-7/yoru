package metainfo

import (
	"fmt"

	"yoru/internal/bt/merkle"
)

func ValidatePieceLayers(
	pieceLayers map[string]string,
	fileTree *FileTree,
	pieceLength int64,
) (err error) {
	fileTree.Walk(nil, func(path []string, ft *FileTree) {
		if err != nil {
			return
		}
		if ft.IsDir() {
			return
		}
		piecesRoot := ft.PiecesRootAsByteArray()
		if !piecesRoot.Ok {
			return
		}
		filePieceLayers, ok := pieceLayers[string(piecesRoot.Value[:])]
		if !ok {
			if ft.File.Length > pieceLength {
				err = fmt.Errorf("no piece layers for file %q", path)
			}
			return
		}
		var layerHashes [][32]byte
		layerHashes, err = merkle.CompactLayerToSliceHashes(filePieceLayers)
		if err != nil {
			err = fmt.Errorf("file %q: %w", path, err)
			return
		}
		root := merkle.RootWithPadHash(layerHashes, HashForPiecePad(pieceLength))
		if root != piecesRoot.Value {
			err = fmt.Errorf("file %q: expected hash %x got %x", path, piecesRoot.Value, root)
			return
		}
	})
	return
}

func HashForPiecePad(pieceLength int64) (hash [32]byte) {
	for blocks := pieceLength / merkle.BlockSize; blocks > 1; blocks /= 2 {
		hash = merkle.Root([][32]byte{hash, hash})
	}
	return
}
