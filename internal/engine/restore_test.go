package engine

import (
	"encoding/json"
	"net"
	"os"
	"path/filepath"
	"slices"
	"testing"
	"time"

	"yoru/internal/bt/bencode"
	"yoru/internal/bt/metainfo"
	"yoru/internal/bt/storage"
)

func savedPack(t *testing.T, sessions, name string, lengths ...int64) metainfo.Hash {
	t.Helper()
	info := metainfo.Info{Name: name, PieceLength: 16}
	var total int64
	for i, n := range lengths {
		info.Files = append(info.Files, metainfo.FileInfo{Path: []string{string(rune('a'+i)) + ".mkv"}, Length: n})
		total += n
	}
	info.Pieces = make([]byte, 20*((total+15)/16))
	body, err := bencode.Marshal(info)
	if err != nil {
		t.Fatal(err)
	}
	mi := metainfo.MetaInfo{InfoBytes: body}
	saveTorrent(t, sessions, &mi, mi.HashInfoBytes().HexString())
	return mi.HashInfoBytes()
}

func rebuilt(e *Engine, hash metainfo.Hash) record {
	for _, r := range e.rebuildSession().Torrents {
		if r.InfoHash == hash.HexString() {
			return r
		}
	}
	return record{}
}

func TestRebuildPicksOnlyWhatWasDownloaded(t *testing.T) {
	cache, sessions := t.TempDir(), t.TempDir()
	hash := savedPack(t, sessions, "Show Pack", 40, 40, 4, 4, 40)
	os.MkdirAll(filepath.Join(cache, "Show Pack"), 0o755)
	for name, size := range map[string]int{"a.mkv": 40, "b.mkv": 40, "c.mkv": 4, "d.mkv": 2} {
		os.WriteFile(filepath.Join(cache, "Show Pack", name), make([]byte, size), 0o644)
	}
	store := storage.NewMapPieceCompletion()
	for _, i := range []int{0, 1, 2} {
		store.Set(metainfo.PieceKey{InfoHash: hash, Index: i}, true)
	}
	store.Set(metainfo.PieceKey{InfoHash: hash, Index: 3}, false)
	e := &Engine{opts: Options{CacheDir: cache, SessionDir: sessions}, pieces: store}
	if r := rebuilt(e, hash); !slices.Equal(r.OnlyFiles, []int{0, 2}) {
		t.Errorf("chose files %v, want the downloaded episode and the whole small file; b.mkv only holds a neighbour's edge", r.OnlyFiles)
	}
}

func TestRebuildGivesASharedNameToTheOneThatHasIt(t *testing.T) {
	for first := range 2 {
		cache, sessions := t.TempDir(), t.TempDir()
		hashes := []metainfo.Hash{savedPack(t, sessions, "Show Pack", 40, 40), savedPack(t, sessions, "show pack", 48, 40)}
		has, other := hashes[first], hashes[1-first]
		dir := filepath.Join(cache, "Show Pack")
		os.MkdirAll(dir, 0o755)
		os.WriteFile(filepath.Join(dir, "a.mkv"), make([]byte, 40), 0o644)
		store := storage.NewMapPieceCompletion()
		store.Set(metainfo.PieceKey{InfoHash: has, Index: 0}, true)
		e := &Engine{opts: Options{CacheDir: cache, SessionDir: sessions}, pieces: store}
		if r := rebuilt(e, other); len(r.OnlyFiles) != 0 || r.Top != suffixed(map[int]string{0: "Show Pack", 1: "show pack"}[1-first], other) {
			t.Errorf("the release without a download took files %v under %q", r.OnlyFiles, r.Top)
		}
		if first == 0 {
			if r := rebuilt(e, has); !slices.Equal(r.OnlyFiles, []int{0}) || r.Top != "" {
				t.Errorf("the downloaded release came back with files %v under %q", r.OnlyFiles, r.Top)
			}
		}
	}
}

func TestSavedTorrentsAreFoundInABracketFolder(t *testing.T) {
	dir := filepath.Join(t.TempDir(), "Anime [Yoru]")
	os.MkdirAll(dir, 0o755)
	os.WriteFile(filepath.Join(dir, "x.torrent"), []byte("x"), 0o644)
	if !savedTorrents(dir) {
		t.Error("a folder with brackets in its name hides the saved torrents")
	}
}

func alone(t *testing.T) *fixture {
	return &fixture{cache: t.TempDir(), session: t.TempDir(), peer: &net.TCPAddr{IP: net.IPv4(127, 0, 0, 1), Port: 1}}
}

func TestTheCrashMarkStaysWhenNothingCameBack(t *testing.T) {
	marker := func(f *fixture) string { return filepath.Join(f.session, runningMarker) }
	f := alone(t)
	os.WriteFile(marker(f), nil, 0o644)
	os.MkdirAll(sessionFile(f.session), 0o755)
	f.start(t)
	if err := f.engine.Ensure(ctx(t)); err == nil {
		t.Fatal("a session that can't be read did not stop the start")
	}
	f.engine.Stop()
	if !exists(marker(f)) {
		t.Error("the crash is forgotten though its downloads were never checked")
	}
	os.Remove(sessionFile(f.session))
	f.start(t)
	if err := f.engine.Ensure(ctx(t)); err != nil {
		t.Fatal(err)
	}
	f.engine.Stop()
	if exists(marker(f)) {
		t.Error("a clean stop left the crash mark")
	}
}

func TestTheCrashMarkStaysWhenAPieceCouldNotBeSaved(t *testing.T) {
	f := alone(t)
	f.start(t)
	if err := f.engine.Ensure(ctx(t)); err != nil {
		t.Fatal(err)
	}
	info := &metainfo.Info{PieceLength: 4, Length: 4, Name: "ep.mkv", Pieces: make([]byte, 20)}
	s := files{base: f.cache, pieces: brokenStore{storage.NewMapPieceCompletion()}, names: f.engine.names, unmarked: &f.engine.unmarked}
	impl, err := s.OpenTorrent(ctx(t), info, metainfo.Hash{1})
	if err != nil {
		t.Fatal(err)
	}
	if err := impl.Piece(info.Piece(0)).MarkComplete(); err == nil {
		t.Fatal("the broken store saved a piece")
	}
	f.engine.Stop()
	if !exists(filepath.Join(f.session, runningMarker)) {
		t.Error("the next start won't check the download whose piece was lost")
	}
}

func TestADownloadAddedAfterACrashIsNotCheckedLater(t *testing.T) {
	f := newFixture(t)
	f.engine.Stop()
	os.WriteFile(filepath.Join(f.session, runningMarker), nil, 0o644)
	f.start(t)
	en := f.add(t, 0)
	f.engine.mu.Lock()
	defer f.engine.mu.Unlock()
	if !f.engine.unclean || f.engine.firstSinceCrashLocked(en.t.InfoHash()) {
		t.Error("a download added in this run is checked as if it came from the crash")
	}
}

func TestNamesInTheSessionGoFirst(t *testing.T) {
	f := alone(t)
	early, late := savedPack(t, f.session, "Show Pack", 40), savedPack(t, f.session, "Show Pack", 48)
	if early.HexString() > late.HexString() {
		early, late = late, early
	}
	body, _ := json.Marshal(sessionDoc{Torrents: []record{
		{InfoHash: early.HexString(), OnlyFiles: []int{0}, Paused: true},
		{InfoHash: late.HexString(), OnlyFiles: []int{0}, Paused: true, Top: "Show Pack"},
	}})
	os.Remove(filepath.Join(f.session, early.HexString()+".torrent"))
	os.WriteFile(sessionFile(f.session), body, 0o644)
	f.start(t)
	if err := f.engine.Ensure(ctx(t)); err != nil {
		t.Fatal(err)
	}
	if got := f.engine.names.top("Show Pack", late); got != "Show Pack" {
		t.Errorf("the release that was there went under %q", got)
	}
	if got := f.engine.names.top("Show Pack", early); got == "Show Pack" {
		t.Error("a release whose details never arrived took the folder of another")
	}
}

func TestATorrentFileIsLookedForOnce(t *testing.T) {
	f := newFixture(t)
	en := f.add(t, 0)
	path := filepath.Join(f.session, en.t.InfoHash().HexString()+".torrent")
	eventually(t, "the saved torrent", func() bool { return exists(path) })
	f.engine.saveSession()
	os.Remove(path)
	f.engine.saveSession()
	if exists(path) {
		t.Error("every save asks the disk for a file it already wrote")
	}
	if err := f.engine.remove(en, true); err != nil {
		t.Fatal(err)
	}
	en = f.add(t, 0)
	f.engine.saveSession()
	if !exists(path) {
		t.Errorf("a download added again has no saved torrent for %s", en.t.Name())
	}
}

func TestACheckCutShortLeavesFinishedEpisodesAlone(t *testing.T) {
	f := newFixture(t)
	en := f.add(t, 0, 2)
	if err := f.client.Await(ctx(t), en.id, 10*time.Second); err != nil {
		t.Fatal(err)
	}
	hash := en.t.InfoHash()
	last := en.t.Files()[2].EndPieceIndex() - 1
	f.engine.Stop()
	doc, err := readSession(f.session)
	if err != nil {
		t.Fatal(err)
	}
	doc.Torrents[0].Verify = true
	body, _ := json.Marshal(doc)
	os.WriteFile(sessionFile(f.session), body, 0o644)
	path := filepath.Join(f.cache, "Show Pack", "Show - 03.mkv")
	damaged := make([]byte, len(f.content["Show - 03.mkv"]))
	os.WriteFile(path, damaged, 0o644)
	en = f.restartAlone(t)
	eventually(t, "the check to end", func() bool {
		f.engine.mu.Lock()
		defer f.engine.mu.Unlock()
		return en.t.Info() != nil && !en.verifying
	})
	if c, _ := f.engine.pieceStore().Get(metainfo.PieceKey{InfoHash: hash, Index: last}); !c.Complete {
		t.Error("a check that was cut short reads every finished episode again")
	}
}
