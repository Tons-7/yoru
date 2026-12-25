//go:build !noboltdb

package storage

import (
	"bytes"
	"encoding/binary"
	"errors"
	"fmt"
	"hash/fnv"
	"os"
	"path/filepath"
	"slices"
	"syscall"
	"testing"

	"go.etcd.io/bbolt"
	bolterrors "go.etcd.io/bbolt/errors"

	"yoru/internal/bt/metainfo"
)

func boltWithRecords(t *testing.T, dir string) []byte {
	t.Helper()
	pc, err := NewBoltPieceCompletion(dir)
	if err != nil {
		t.Fatal(err)
	}
	for _, ih := range []metainfo.Hash{{1}, {2}} {
		for i := range 50 {
			if err := pc.Set(metainfo.PieceKey{InfoHash: ih, Index: i}, true); err != nil {
				t.Fatal(err)
			}
		}
	}
	pc.Close()
	b, err := os.ReadFile(filepath.Join(dir, ".torrent.bolt.db"))
	if err != nil {
		t.Fatal(err)
	}
	return b
}

func boltPageSize(b []byte) int { return int(binary.LittleEndian.Uint32(b[24:28])) }

func expectRecovered(t *testing.T, dir string, b []byte) {
	t.Helper()
	if err := os.WriteFile(filepath.Join(dir, ".torrent.bolt.db"), b, 0o644); err != nil {
		t.Fatal(err)
	}
	pc, reset, err := NewBoltPieceCompletionRecovering(dir)
	if err != nil || !reset {
		t.Fatalf("reset %v, err %v; want the damaged db moved aside and a fresh one opened", reset, err)
	}
	defer pc.Close()
	if c, err := pc.Get(metainfo.PieceKey{InfoHash: metainfo.Hash{1}, Index: 0}); err != nil || c.Ok {
		t.Fatalf("fresh db answers %+v, %v", c, err)
	}
	kept, _ := filepath.Glob(filepath.Join(dir, ".torrent.bolt.db.damaged-*"))
	if len(kept) != 1 {
		t.Fatalf("damaged copies kept: %v, want one", kept)
	}
	if was, err := os.ReadFile(kept[0]); err != nil || !bytes.Equal(was, b) {
		t.Fatalf("the kept copy differs from the damaged file (%d bytes, %v)", len(was), err)
	}
}

func TestOnlyDamageCountsAsDamage(t *testing.T) {
	for _, err := range []error{
		syscall.Errno(5),
		&os.PathError{Op: "open", Path: "x", Err: os.ErrPermission},
		fmt.Errorf("opening: %w", bolterrors.ErrTimeout),
		errors.New("mmap: not enough memory"),
	} {
		if damaged(err) {
			t.Errorf("%v counts as damage, so the record would be thrown away", err)
		}
	}
	for _, err := range []error{bolterrors.ErrChecksum, bolterrors.ErrInvalid, errors.New("opening: page 3: unexpected type")} {
		if !damaged(err) {
			t.Errorf("%v does not count as damage", err)
		}
	}
}

func TestBoltRecoversFromABadFreelistPage(t *testing.T) {
	dir, err := os.MkdirTemp("", "bolt-freelist")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { os.RemoveAll(dir) })
	b := boltWithRecords(t, dir)
	ps := boltPageSize(b)
	for _, at := range []int{0, ps} {
		meta := b[at+16 : at+80]
		copy(meta[32:40], meta[16:24])
		h := fnv.New64a()
		h.Write(meta[:56])
		binary.LittleEndian.PutUint64(meta[56:64], h.Sum64())
	}
	expectRecovered(t, dir, b)
}

func TestBoltRecoversFromZeroedDataPages(t *testing.T) {
	dir, err := os.MkdirTemp("", "bolt-zeroed")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { os.RemoveAll(dir) })
	b := boltWithRecords(t, dir)
	ps := boltPageSize(b)
	freelist := int(binary.LittleEndian.Uint64(b[48:56]))
	for page := 2; (page+1)*ps <= len(b); page++ {
		if page != freelist {
			clear(b[page*ps : (page+1)*ps])
		}
	}
	expectRecovered(t, dir, b)
}

func markRootFree(t *testing.T, b []byte) {
	t.Helper()
	ps := boltPageSize(b)
	meta := b[16:80]
	if next := b[ps+16 : ps+80]; binary.LittleEndian.Uint64(next[48:56]) > binary.LittleEndian.Uint64(meta[48:56]) {
		meta = next
	}
	root := binary.LittleEndian.Uint64(meta[16:24])
	list := b[int(binary.LittleEndian.Uint64(meta[32:40]))*ps:]
	count := int(binary.LittleEndian.Uint16(list[10:12]))
	ids := []uint64{root}
	for i := range count {
		ids = append(ids, binary.LittleEndian.Uint64(list[16+8*i:]))
	}
	slices.Sort(ids)
	binary.LittleEndian.PutUint16(list[10:12], uint16(len(ids)))
	for i, id := range ids {
		binary.LittleEndian.PutUint64(list[16+8*i:], id)
	}
}

func TestBoltRecoversFromAStaleFreelist(t *testing.T) {
	dir := t.TempDir()
	b := boltWithRecords(t, dir)
	markRootFree(t, b)
	expectRecovered(t, dir, b)
}

func TestBoltSetReportsAStaleFreelist(t *testing.T) {
	dir := t.TempDir()
	b := boltWithRecords(t, dir)
	markRootFree(t, b)
	p := filepath.Join(dir, ".torrent.bolt.db")
	if err := os.WriteFile(p, b, 0o644); err != nil {
		t.Fatal(err)
	}
	db, err := bbolt.Open(p, 0o660, nil)
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	pc := boltPieceCompletion{&guardedBolt{DB: db}}
	for range 2 {
		if err := pc.Set(metainfo.PieceKey{InfoHash: metainfo.Hash{1}, Index: 0}, false); err == nil {
			t.Fatal("a write over a page the list calls free was not reported")
		}
	}
}

func TestBoltSetsManyPiecesIncompleteAtOnce(t *testing.T) {
	pc, err := NewBoltPieceCompletion(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	defer pc.Close()
	db := pc.(*boltPieceCompletion).db
	a, b := metainfo.Hash{0xa}, metainfo.Hash{0xb}
	for i := range 4 {
		pc.Set(metainfo.PieceKey{InfoHash: a, Index: i}, true)
		pc.Set(metainfo.PieceKey{InfoHash: b, Index: i}, true)
	}
	writes := func() int64 { s := db.Stats(); return s.TxStats.GetWrite() }
	many := pc.(interface {
		SetIncomplete(metainfo.Hash, []int) error
	})
	before := writes()
	if err := many.SetIncomplete(a, []int{1, 2, 9}); err != nil {
		t.Fatal(err)
	}
	after := writes()
	if after == before {
		t.Fatal("nothing was written")
	}
	if err := many.SetIncomplete(a, []int{1, 2, 9}); err != nil || writes() != after {
		t.Errorf("pieces already known as missing were written again (%v)", err)
	}
	for i, want := range map[int]Completion{0: {Ok: true, Complete: true}, 1: {Ok: true}, 2: {Ok: true}, 3: {Ok: true, Complete: true}, 9: {Ok: true}} {
		if c, _ := pc.Get(metainfo.PieceKey{InfoHash: a, Index: i}); c != want {
			t.Errorf("piece %d = %+v, want %+v", i, c, want)
		}
	}
	if c, _ := pc.Get(metainfo.PieceKey{InfoHash: b, Index: 1}); !c.Complete {
		t.Error("another torrent's piece was forgotten")
	}
}

func TestDamagedCopiesArePrunedInABracketFolder(t *testing.T) {
	dir := filepath.Join(t.TempDir(), "Yoru [data]")
	os.MkdirAll(dir, 0o755)
	p := filepath.Join(dir, ".torrent.bolt.db")
	for _, at := range []string{"1", "2", "3"} {
		os.WriteFile(p+".damaged-"+at, nil, 0o644)
	}
	pruneDamaged(p, 2)
	left, _ := os.ReadDir(dir)
	if len(left) != 2 || left[0].Name() != ".torrent.bolt.db.damaged-2" {
		t.Errorf("kept %v, want the two latest copies", left)
	}
}

func TestBoltForgetKeepsOtherTorrents(t *testing.T) {
	pc, err := NewBoltPieceCompletion(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	defer pc.Close()
	a, b := metainfo.Hash{0xa}, metainfo.Hash{0xb}
	for i := range 3 {
		pc.Set(metainfo.PieceKey{InfoHash: a, Index: i}, true)
		pc.Set(metainfo.PieceKey{InfoHash: b, Index: i}, true)
	}
	forget := pc.(interface{ Forget(metainfo.Hash) error })
	if err := forget.Forget(a); err != nil {
		t.Fatal(err)
	}
	if err := forget.Forget(metainfo.Hash{0xc}); err != nil {
		t.Fatal(err)
	}
	for i := range 3 {
		if c, _ := pc.Get(metainfo.PieceKey{InfoHash: a, Index: i}); c.Ok {
			t.Fatalf("forgotten piece %d still known", i)
		}
		if c, _ := pc.Get(metainfo.PieceKey{InfoHash: b, Index: i}); !c.Ok || !c.Complete {
			t.Fatalf("other torrent's piece %d lost: %+v", i, c)
		}
	}
}

func TestBoltCompletionRecoversOnlyFromDamage(t *testing.T) {
	dir := t.TempDir()
	db := filepath.Join(dir, ".torrent.bolt.db")
	if err := os.WriteFile(db, []byte("not a bolt database, not at all, just text long enough to read"), 0o644); err != nil {
		t.Fatal(err)
	}
	pc, reset, err := NewBoltPieceCompletionRecovering(dir)
	if err != nil || !reset {
		t.Fatalf("damaged db: reset %v, err %v; want it moved aside and a fresh one opened", reset, err)
	}
	pc.Close()

	held, err := NewBoltPieceCompletion(dir)
	if err != nil {
		t.Fatal(err)
	}
	defer held.Close()
	if _, reset, err := NewBoltPieceCompletionRecovering(dir); err == nil || reset {
		t.Fatalf("held db: reset %v, err %v; want an error and nothing moved", reset, err)
	}
	if _, err := os.Stat(db); err != nil {
		t.Fatalf("the held db was moved: %v", err)
	}
}

func TestBoltRecoversFromAKeyThatPointsNowhere(t *testing.T) {
	dir := t.TempDir()
	b := boltWithRecords(t, dir)
	ps := boltPageSize(b)
	spoiled := 0
	for at := 2 * ps; at+ps <= len(b); at += ps {
		page := b[at:]
		if binary.LittleEndian.Uint16(page[8:]) == 2 && binary.LittleEndian.Uint16(page[10:]) == 50 {
			binary.LittleEndian.PutUint32(page[16+16*20+4:], 0x7ffffff0)
			spoiled++
		}
	}
	if spoiled == 0 {
		t.Fatal("no page of records found, so this checks nothing")
	}
	expectRecovered(t, dir, b)
}
