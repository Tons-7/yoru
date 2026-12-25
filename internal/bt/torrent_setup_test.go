package bt

import (
	"fmt"
	"math/rand/v2"
	"testing"
	"time"

	"github.com/go-quicktest/qt"

	"yoru/internal/bt/metainfo"
)

func manyFiles(files, pieces int) *metainfo.Info {
	info := &metainfo.Info{Name: "pack", PieceLength: 1 << 14, Pieces: make([]byte, pieces*20)}
	left := int64(pieces) << 14
	for i := range files {
		size := int64(100)
		if i == files-1 {
			size = left
		}
		left -= size
		info.Files = append(info.Files, metainfo.FileInfo{Length: size, Path: []string{fmt.Sprint(i)}})
	}
	return info
}

func TestTheFileListIsThereAsSoonAsTheInfoIs(t *testing.T) {
	const files, pieces = 50_000, 1_000
	tor := newTestingClient(t).newTorrentForTesting()
	seen := make(chan string, 1)
	go func() {
		defer func() {
			if r := recover(); r != nil {
				seen <- fmt.Sprintf("panic: %v", r)
			}
		}()
		for tor.Info() == nil {
		}
		seen <- fmt.Sprintf("%d files, %d pieces, %d bytes", len(tor.Files()), len(tor.pieces), tor.Length())
	}()
	qt.Assert(t, qt.IsNil(tor.setInfoUnlocked(manyFiles(files, pieces))))
	qt.Check(t, qt.Equals(<-seen, fmt.Sprintf("%d files, %d pieces, %d bytes", files, pieces, pieces<<14)))
}

func TestPieceFileRanges(t *testing.T) {
	src := rand.New(rand.NewPCG(1, 2))
	for range 200 {
		var files []*File
		var offset int64
		for range src.IntN(12) + 1 {
			f := &File{offset: offset, length: int64(src.IntN(4)) * int64(src.IntN(30))}
			files = append(files, f)
			offset += f.length + int64(src.IntN(2)*src.IntN(20))
		}
		for at := int64(0); at <= offset+5; at++ {
			first, end := 0, len(files)
			for i, f := range files {
				if f.offset+f.length > at {
					first = i
					break
				}
			}
			for i, f := range files {
				if f.offset >= at {
					end = i
					break
				}
			}
			qt.Assert(t, qt.Equals(pieceFirstFileIndex(at, files), first))
			qt.Assert(t, qt.Equals(pieceEndFileIndex(at, files), end))
		}
	}
}

func TestManyTinyFilesAreSetUpQuickly(t *testing.T) {
	cl := newTestingClient(t)
	tor := cl.newTorrentForTesting()
	cl.lock()
	defer cl.unlock()
	tor.info = manyFiles(100_000, 100_000)
	tor.initFiles()
	start := time.Now()
	tor.makePieces()
	if took := time.Since(start); took > 2*time.Second {
		t.Errorf("sorting 100,000 files into 100,000 pieces took %v", took)
	}
	tor.info, tor.pieces = nil, nil
}

func TestATorrentKeepsALimitedNumberOfTrackers(t *testing.T) {
	cl := newTestingClient(t)
	tor, _ := cl.AddTorrentInfoHash(metainfo.HashBytes([]byte("x")))
	urls := func(prefix string) (ret []string) {
		for i := range 200 {
			ret = append(ret, fmt.Sprintf("udp://%s%d.test:80/announce", prefix, i))
		}
		return
	}
	count := func() (n int) {
		for _, tier := range tor.announceList {
			n += len(tier)
		}
		return
	}
	tor.AddTrackers([][]string{urls("a")[:20], urls("b")[:5]})
	qt.Check(t, qt.Equals(count(), 25))
	tor.AddTrackers([][]string{urls("a"), urls("c")})
	qt.Check(t, qt.Equals(count(), maxTrackersPerTorrent))
	qt.Check(t, qt.Equals(tor.announceList[1][0], "udp://b0.test:80/announce"))
	tor.AddTrackers([][]string{urls("d")})
	qt.Check(t, qt.Equals(count(), maxTrackersPerTorrent))
}
