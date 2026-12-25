package engine

import (
	"io"
	"log/slog"
	"testing"
	"time"

	"yoru/internal/bt"
	"yoru/internal/bt/hybridtest"
	"yoru/internal/bt/metainfo"
	infohash_v2 "yoru/internal/bt/types/infohash-v2"
)

func TestAHybridTorrentKeepsItsPlaceUnderItsShortV2Hash(t *testing.T) {
	info, layers := hybridtest.Info("pack", 32<<10, []hybridtest.File{
		{Name: "Show - 01.mkv", Data: make([]byte, 100<<10)},
		{Name: "Show - 02.mkv", Data: make([]byte, 80<<10)},
	})
	mi := hybridtest.MetaInfo(info, layers)
	v2 := infohash_v2.HashBytes(mi.InfoBytes)
	listed := (&metainfo.Magnet{InfoHash: *v2.ToShort()}).String()

	e, err := New(Options{CacheDir: t.TempDir(), SessionDir: t.TempDir()}, slog.New(slog.NewTextHandler(io.Discard, nil)))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(e.Stop)
	e.configure = quietConfig
	e.onNew = func(tt *bt.Torrent) {
		if err := tt.SetInfoBytes(mi.InfoBytes); err != nil {
			t.Error(err)
		}
	}
	c := ctx(t)
	if err := e.Ensure(c); err != nil {
		t.Fatal(err)
	}
	if _, err := e.inspect(c, listed); err != nil {
		t.Fatal(err)
	}
	en, err := e.add(c, listed, "01")
	if err != nil {
		t.Fatal(err)
	}
	if en.t.InfoHash() != mi.HashInfoBytes() {
		t.Fatal("the torrent did not move to its v1 hash")
	}
	alone := func(when string) {
		t.Helper()
		e.mu.Lock()
		defer e.mu.Unlock()
		if len(e.byID) != 1 || e.byID[en.id] != en {
			t.Fatalf("%s: %d downloads for one torrent", when, len(e.byID))
		}
	}

	d, err := e.inspect(c, listed)
	if err != nil {
		t.Fatal(err)
	}
	if !d.Files[0].Included || d.Files[1].Included {
		t.Errorf("looked at again, its files read %+v", d.Files)
	}
	if p := en.t.Files()[0].Priority(); p == bt.PiecePriorityNone {
		t.Error("looking at it again switched its episode off")
	}
	alone("looked at again")

	again, err := e.add(c, listed, "02")
	if err != nil {
		t.Fatal(err)
	}
	if again != en || !en.selected[0] || !en.selected[1] {
		t.Error("the next episode did not join the running download")
	}
	alone("added again")

	e.mu.Lock()
	e.inspected[*v2.ToShort()] = &inspection{t: en.t}
	e.expireInspectedLocked(time.Now())
	e.mu.Unlock()
	select {
	case <-en.t.Closed():
		t.Error("an old look at it dropped the running download")
	default:
	}
}
