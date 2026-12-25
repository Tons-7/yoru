//go:build !noboltdb

package storage

import (
	"encoding/binary"
	"hash/fnv"
	"os"
	"path/filepath"
	"testing"
	"time"

	"yoru/internal/bt/metainfo"
)

func TestARecordThatCannotBeReadDoesNotEndYoru(t *testing.T) {
	for name, spoil := range map[string]func(meta []byte){
		"a page is gone": func(meta []byte) {
			binary.LittleEndian.PutUint64(meta[16:24], 1<<22)
			h := fnv.New64a()
			h.Write(meta[:56])
			binary.LittleEndian.PutUint64(meta[56:64], h.Sum64())
		},
		"the first pages are gone": func(meta []byte) { clear(meta) },
	} {
		t.Run(name, func(t *testing.T) {
			dir := t.TempDir()
			b := boltWithRecords(t, dir)
			pc, err := NewBoltPieceCompletion(dir)
			if err != nil {
				t.Fatal(err)
			}
			ps := boltPageSize(b)
			spoiled := append([]byte(nil), b...)
			for _, at := range []int{0, ps} {
				spoil(spoiled[at+16 : at+80])
			}
			write := func(b []byte) {
				f, err := os.OpenFile(filepath.Join(dir, ".torrent.bolt.db"), os.O_WRONLY, 0)
				if err != nil {
					t.Fatal(err)
				}
				defer f.Close()
				if _, err := f.WriteAt(b[:2*ps], 0); err != nil {
					t.Fatal(err)
				}
			}
			write(spoiled)
			key := metainfo.PieceKey{InfoHash: metainfo.Hash{1}, Index: 0}
			done := make(chan struct{})
			go func() {
				defer close(done)
				for range 3 {
					if c, err := pc.Get(key); err == nil || c.Ok {
						t.Errorf("an unreadable record answers %+v, %v", c, err)
					}
					if err := pc.Set(key, false); err == nil {
						t.Error("a write to an unreadable record was not reported")
					}
				}
				pc.Close()
			}()
			select {
			case <-done:
			case <-time.After(20 * time.Second):
				t.Fatal("a call on the unreadable record never came back")
			}
			write(b)
			again, err := NewBoltPieceCompletion(dir)
			if err != nil {
				t.Fatalf("the record stays held after it was closed: %v", err)
			}
			defer again.Close()
			if c, err := again.Get(key); err != nil || !c.Complete {
				t.Errorf("the record answers %+v, %v once it is back", c, err)
			}
		})
	}
}
