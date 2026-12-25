package engine

import (
	"bytes"
	"context"
	"math/rand/v2"
	"net"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"yoru/internal/bt"
	"yoru/internal/bt/hybridtest"
	"yoru/internal/bt/metainfo"
	"yoru/internal/bt/storage"
	infohash_v2 "yoru/internal/bt/types/infohash-v2"
)

func eventually(t *testing.T, what string, ok func() bool) {
	t.Helper()
	for end := time.Now().Add(15 * time.Second); !ok(); time.Sleep(20 * time.Millisecond) {
		if time.Now().After(end) {
			t.Fatalf("waited 15s for %s", what)
		}
	}
}

func (f *fixture) add(t *testing.T, files ...int) *entry {
	t.Helper()
	c := ctx(t)
	in, err := f.client.Inspect(c, f.magnet)
	if err != nil {
		t.Fatal(err)
	}
	var id int
	for _, i := range files {
		added, err := f.client.Add(c, f.magnet, in.Details.Files[i])
		if err != nil {
			t.Fatal(err)
		}
		id = added.ID
	}
	en, err := f.engine.entryByID(id)
	if err != nil {
		t.Fatal(err)
	}
	return en
}

func (f *fixture) restartAlone(t *testing.T) *entry {
	t.Helper()
	f.engine.Stop()
	f.peer = &net.TCPAddr{IP: net.IPv4(127, 0, 0, 1), Port: 1}
	f.start(t)
	live, err := f.client.Live(ctx(t))
	if err != nil || len(live) != 1 {
		t.Fatalf("after a restart: %v %v", live, err)
	}
	var en *entry
	for _, id := range live {
		en, err = f.engine.entryByID(id)
	}
	if err != nil {
		t.Fatal(err)
	}
	return en
}

func completes(en *entry, pieces ...int) bool {
	for _, i := range pieces {
		if !en.t.Piece(i).State().Complete {
			return false
		}
	}
	return true
}

func TestAFileWrittenAgainForgetsItsOldPieces(t *testing.T) {
	dir := t.TempDir()
	path := filepath.Join(dir, "ep.mkv")
	info := &metainfo.Info{PieceLength: 4, Length: 12, Name: "ep.mkv", Pieces: make([]byte, 60)}
	told := make(chan [2]int, 4)
	ft := &fileTorrent{base: dir, info: info, pieces: storage.NewMapPieceCompletion(), files: []segment{{path: path, length: 12}},
		sparse: map[string]bool{}, vanished: func(_ metainfo.Hash, first, last int) { told <- [2]int{first, last} }}
	one, two := filePiece{ft, info.Piece(0)}, filePiece{ft, info.Piece(1)}
	if _, err := one.WriteAt([]byte("1234"), 0); err != nil {
		t.Fatal(err)
	}
	one.MarkComplete()
	os.Remove(path)
	if _, err := two.WriteAt([]byte("5678"), 0); err != nil {
		t.Fatal(err)
	}
	if c := one.Completion(); !c.Ok || c.Complete {
		t.Errorf("a piece deleted with its file = %+v, want incomplete", c)
	}
	select {
	case got := <-told:
		if got != [2]int{0, 2} {
			t.Errorf("told about pieces %v", got)
		}
	case <-time.After(5 * time.Second):
		t.Error("nobody was told the file is gone")
	}
}

func hybridFiles() []hybridtest.File {
	noise := func(n int) []byte {
		src := rand.New(rand.NewPCG(uint64(n), 3))
		b := make([]byte, n)
		for i := range b {
			b[i] = byte(src.Uint32())
		}
		return b
	}
	return []hybridtest.File{{Name: "a.nfo", Data: noise(100)}, {Name: "b.mkv", Data: noise(200_000)}, {Name: "c.mkv", Data: noise(150_000)}}
}

func writeHybrid(t *testing.T, dir string) *metainfo.MetaInfo {
	t.Helper()
	files := hybridFiles()
	for _, f := range files {
		p := filepath.Join(dir, "Hybrid", f.Name)
		os.MkdirAll(filepath.Dir(p), 0o755)
		if err := os.WriteFile(p, f.Data, 0o644); err != nil {
			t.Fatal(err)
		}
	}
	return hybridtest.MetaInfo(hybridtest.Info("Hybrid", 64<<10, files))
}

func saveTorrent(t *testing.T, session string, mi *metainfo.MetaInfo, name string) {
	t.Helper()
	if err := writeMetainfo(filepath.Join(session, name+".torrent"), *mi); err != nil {
		t.Fatal(err)
	}
}

func TestASavedHybridTorrentDoesNotStopTheStart(t *testing.T) {
	f := newFixture(t)
	f.engine.Stop()
	good := writeHybrid(t, f.cache)
	good.Announce = "http://127.0.0.1:1/announce"

	info, layers := hybridtest.Info("Hybrid two", 64<<10, hybridFiles())
	v2only := info
	v2only.Files, v2only.Pieces = nil, nil
	second := hybridtest.MetaInfo(v2only, layers)
	second.Announce = good.Announce
	secondV2 := infohash_v2.HashBytes(second.InfoBytes)

	info.Pieces = nil
	bad := hybridtest.MetaInfo(info, layers)

	names := []string{good.HashInfoBytes().HexString(), secondV2.ToShort().HexString(), bad.HashInfoBytes().HexString()}
	for i, mi := range []*metainfo.MetaInfo{good, second, bad} {
		saveTorrent(t, f.session, mi, names[i])
	}
	doc := `{"torrents":[{"info_hash":"` + strings.Join(names, `","only_files":[0]},{"info_hash":"`) + `","only_files":[0]}]}`
	if err := os.WriteFile(sessionFile(f.session), []byte(doc), 0o644); err != nil {
		t.Fatal(err)
	}

	f.start(t)
	f.engine.configure = func(cfg *bt.ClientConfig) {
		quietConfig(cfg)
		cfg.DisableTrackers = false
	}
	live, err := f.client.Live(ctx(t))
	if err != nil {
		t.Fatal(err)
	}
	if len(live) != 3 {
		t.Fatalf("%d torrents came back, want all three", len(live))
	}
	for i, name := range names {
		var h metainfo.Hash
		h.FromHexString(name)
		f.engine.mu.Lock()
		en := f.engine.byHash[h]
		f.engine.mu.Unlock()
		if en == nil {
			t.Fatalf("torrent %d is gone", i)
		}
		if has := en.t.Info() != nil; has != (i < 2) {
			t.Errorf("torrent %d has its file list: %v", i, has)
		}
	}
}

func TestPaddingAndEmptyFilesDoNotCountAsMissing(t *testing.T) {
	f := newFixture(t)
	if err := f.engine.Ensure(context.Background()); err != nil {
		t.Fatal(err)
	}
	info := metainfo.Info{Name: "Padded", PieceLength: 64 << 10, Files: []metainfo.FileInfo{
		{Path: []string{"a.mkv"}, Length: 100_000},
		{Path: []string{"empty.txt"}, Length: 0},
		{Path: []string{".pad", "31072"}, Length: 31_072, ExtendedFileAttrs: metainfo.ExtendedFileAttrs{Attr: "p"}},
		{Path: []string{"gone.mkv"}, Length: 65_536},
	}}
	info.Pieces = make([]byte, 60)
	tt, err := f.engine.cl.AddTorrent(hybridtest.MetaInfo(info, nil))
	if err != nil {
		t.Fatal(err)
	}
	for _, file := range tt.Files()[:1] {
		p := f.engine.names.filePath(tt, file)
		os.MkdirAll(filepath.Dir(p), 0o755)
		os.WriteFile(p, make([]byte, file.Length()), 0o644)
	}
	store := f.engine.pieceStore()
	for i := range 3 {
		store.Set(metainfo.PieceKey{InfoHash: tt.InfoHash(), Index: i}, true)
	}
	f.engine.forgetMissing(tt)
	var kept []bool
	for i := range 3 {
		c, _ := store.Get(metainfo.PieceKey{InfoHash: tt.InfoHash(), Index: i})
		kept = append(kept, c.Complete)
	}
	if want := []bool{true, true, false}; !slices.Equal(kept, want) {
		t.Errorf("pieces kept %v, want %v", kept, want)
	}
}

func TestADriveThatWasAwayKeepsItsEpisodes(t *testing.T) {
	f := newFixture(t)
	en := f.add(t, 0)
	if err := f.client.Await(ctx(t), en.id, 10*time.Second); err != nil {
		t.Fatal(err)
	}
	en = f.restartAlone(t)
	eventually(t, "the finished episode", func() bool { return completes(en, 0, 1, 2, 3) })
	away := f.cache + "-away"
	eventually(t, "the folder to be let go", func() bool { return os.Rename(f.cache, away) == nil })
	en.t.Piece(1).UpdateCompletion()
	if completes(en, 1) {
		t.Fatal("a piece on a missing drive counts as there")
	}
	if err := f.engine.setFileIncluded(en, 0, true); err != nil {
		t.Fatal(err)
	}
	f.engine.forgetMissing(en.t)
	store := f.engine.pieceStore()
	for i := range 4 {
		if c, _ := store.Get(metainfo.PieceKey{InfoHash: en.t.InfoHash(), Index: i}); !c.Complete {
			t.Fatalf("piece %d was forgotten because the drive is away", i)
		}
	}
	os.RemoveAll(f.cache)
	if err := os.Rename(away, f.cache); err != nil {
		t.Fatal(err)
	}
	eventually(t, "the pieces to count again", func() bool { return completes(en, 0, 1, 2, 3) })
}

func TestARemovedHalfEpisodeForgetsWhatArrived(t *testing.T) {
	f := newFixture(t, slowSeed)
	en := f.add(t, 1)
	partly := func() (n int) {
		file := en.t.Files()[1]
		for k := file.BeginPieceIndex() + 1; k < file.EndPieceIndex()-1; k++ {
			if left := en.t.PieceBytesMissing(k); !en.t.Piece(k).State().Complete && left < en.t.Piece(k).Info().Length() {
				n++
			}
		}
		return n
	}
	eventually(t, "part of a piece", func() bool { return partly() > 0 })
	en.t.DisallowDataDownload()
	for _, pc := range en.t.PeerConns() {
		pc.Close()
	}
	time.Sleep(200 * time.Millisecond)
	if partly() == 0 {
		t.Skip("the pieces finished first")
	}
	if err := f.engine.deleteFile(en, 1); err != nil {
		t.Fatal(err)
	}
	if n := partly(); n != 0 {
		t.Errorf("%d pieces still count chunks that were deleted", n)
	}
}

func TestDamageAfterACrashIsFound(t *testing.T) {
	for _, crashed := range []bool{true, false} {
		f := newFixture(t)
		en := f.add(t, 0)
		if err := f.client.Await(ctx(t), en.id, 10*time.Second); err != nil {
			t.Fatal(err)
		}
		f.engine.pieceStore().Set(metainfo.PieceKey{InfoHash: en.t.InfoHash(), Index: 2}, false)
		f.engine.Stop()
		path := filepath.Join(f.cache, "Show Pack", "Show - 01.mkv")
		body, err := os.ReadFile(path)
		if err != nil {
			t.Fatal(err)
		}
		copy(body[64<<10:], bytes.Repeat([]byte{0}, 5000))
		if err := os.WriteFile(path, body, 0o644); err != nil {
			t.Fatal(err)
		}
		if crashed {
			if err := os.WriteFile(filepath.Join(f.session, runningMarker), nil, 0o644); err != nil {
				t.Fatal(err)
			}
		}
		en = f.restartAlone(t)
		if crashed {
			eventually(t, "the check", func() bool { return completes(en, 0, 2, 3) && !completes(en, 1) })
			continue
		}
		time.Sleep(500 * time.Millisecond)
		if !completes(en, 0, 1, 3) || completes(en, 2) {
			t.Error("a normal start checked the whole episode again")
		}
	}
}
