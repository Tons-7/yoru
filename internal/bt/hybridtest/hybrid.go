package hybridtest

import (
	"crypto/sha1"

	"yoru/internal/bt/bencode"
	"yoru/internal/bt/merkle"
	"yoru/internal/bt/metainfo"
)

type File struct {
	Name string
	Data []byte
}

func Info(name string, pieceLength int64, files []File) (metainfo.Info, map[string]string) {
	info := metainfo.Info{Name: name, PieceLength: pieceLength, MetaVersion: 2}
	info.FileTree.Dir = map[string]metainfo.FileTree{}
	layers := map[string]string{}
	for i, f := range files {
		last := i == len(files)-1
		size := int64(len(f.Data))
		whole := merkle.NewHash()
		whole.Write(f.Data)
		var hashes [][32]byte
		var layer []byte
		for at := int64(0); at < size; at += pieceLength {
			piece := f.Data[at:min(size, at+pieceLength)]
			h := merkle.NewHash()
			h.Write(piece)
			sum := h.SumMinLength(nil, int(pieceLength))
			hashes = append(hashes, [32]byte(sum))
			layer = append(layer, sum...)
			v1 := sha1.New()
			v1.Write(piece)
			if !last {
				v1.Write(make([]byte, pieceLength-int64(len(piece))))
			}
			info.Pieces = v1.Sum(info.Pieces)
		}
		root := [32]byte(whole.Sum(nil))
		if len(hashes) > 1 {
			root = merkle.RootWithPadHash(hashes, metainfo.HashForPiecePad(pieceLength))
			layers[string(root[:])] = string(layer)
		}
		info.FileTree.Dir[f.Name] = metainfo.FileTree{File: metainfo.FileTreeFile{Length: size, PiecesRoot: string(root[:])}}
		info.Files = append(info.Files, metainfo.FileInfo{Path: []string{f.Name}, Length: size})
		if pad := int64(len(hashes))*pieceLength - size; pad > 0 && !last {
			info.Files = append(info.Files, metainfo.FileInfo{
				Path: []string{".pad", f.Name}, Length: pad, ExtendedFileAttrs: metainfo.ExtendedFileAttrs{Attr: "p"},
			})
		}
	}
	return info, layers
}

func MetaInfo(info metainfo.Info, layers map[string]string) *metainfo.MetaInfo {
	return &metainfo.MetaInfo{InfoBytes: bencode.MustMarshal(&info), PieceLayers: layers}
}
