package engine

import (
	"errors"
	"fmt"
	"maps"
	"os"
	"slices"
	"time"

	"yoru/internal/bt"
	"yoru/internal/bt/metainfo"
	"yoru/internal/bt/storage"
	"yoru/internal/torrent"
)

var errNoFile = errors.New("no such file")

var (
	errAway      = fmt.Errorf("%w: the episodes folder can't be reached", torrent.ErrUnavailable)
	errUnwritten = fmt.Errorf("%w: the removal couldn't be saved, so the file was kept. Restart Yoru, then remove it again", torrent.ErrUnavailable)
	errChecking  = fmt.Errorf("%w: this download is still being checked, so the file was kept. Try again in a few minutes", torrent.ErrUnavailable)
	settleWait   = 10 * time.Second
)

func (e *Engine) fileOf(en *entry, i int) (*bt.File, error) {
	if en.t.Info() == nil || i < 0 || i >= len(en.t.Files()) {
		return nil, errNoFile
	}
	return en.t.Files()[i], nil
}

func (e *Engine) folderAway() bool {
	_, err := os.Stat(e.opts.CacheDir)
	return err != nil
}

func (en *entry) take(i int) {
	en.selected[i] = true
	delete(en.resting, i)
	delete(en.freeing, i)
}

func (e *Engine) setFileIncluded(en *entry, i int, on bool) error {
	f, err := e.fileOf(en, i)
	if err != nil {
		return err
	}
	en.files.Lock()
	if on {
		if e.fileGone(en.t, f) {
			e.forgetPieces(en, f, false)
		}
	}
	e.mu.Lock()
	if on {
		en.take(i)
	} else {
		if en.selected[i] {
			en.resting[i] = true
		}
		delete(en.selected, i)
	}
	e.mu.Unlock()
	en.files.Unlock()
	e.apply(en)
	e.refocus()
	e.saveSession()
	return nil
}

func (e *Engine) deleteFile(en *entry, i int) error {
	f, err := e.fileOf(en, i)
	if err != nil {
		return err
	}
	if e.folderAway() {
		return errAway
	}
	e.mu.Lock()
	wanted := en.selected[i]
	e.mu.Unlock()
	if err := e.setFileIncluded(en, i, false); err != nil {
		return err
	}
	defer e.saveSession()
	carryOn := func() {
		if !wanted {
			return
		}
		e.mu.Lock()
		en.take(i)
		e.mu.Unlock()
		e.apply(en)
		e.refocus()
	}
	gone := func() {
		e.mu.Lock()
		delete(en.resting, i)
		e.mu.Unlock()
	}
	if e.names.shared(e.names.filePath(en.t, f), en.t.InfoHash(), e.held()) {
		gone()
		return nil
	}
	en.files.Lock()
	defer en.files.Unlock()
	if err := settle(en, f); err != nil {
		carryOn()
		return err
	}
	if err := e.forgetPieces(en, f, true); err != nil {
		carryOn()
		return err
	}
	gone()
	err = e.freeFile(en, i)
	unsupported := errors.Is(err, errors.ErrUnsupported)
	switch {
	case err == nil:
		settle(en, f)
		e.forgetPieces(en, f, true)
	case inUse(err), unsupported:
		e.mu.Lock()
		en.freeing[i] = unsupported
		e.mu.Unlock()
		if unsupported {
			e.log.Info("this system can't free part of a file; the removed episode's data stays until its neighbours go",
				"name", en.t.Name(), "file", i)
		}
		return nil
	}
	return err
}

func settle(en *entry, f *bt.File) error {
	until := time.Now().Add(settleWait)
	for k := f.BeginPieceIndex(); k < f.EndPieceIndex(); k++ {
		for {
			s := en.t.Piece(k).State()
			if !s.Checking && !s.Marking {
				break
			}
			if time.Now().After(until) {
				return errChecking
			}
			select {
			case <-en.t.Closed():
				return nil
			case <-time.After(20 * time.Millisecond):
			}
		}
	}
	return nil
}

func (e *Engine) freeFile(en *entry, i int) error {
	f := en.t.Files()[i]
	path := e.names.filePath(en.t, f)
	if !e.names.owns(en.t, path) {
		return nil
	}
	head, tail := e.sharedEdges(en, f)
	switch {
	case head == 0 && tail == 0:
		if err := os.Remove(path); err != nil && !os.IsNotExist(err) {
			return err
		}
		return nil
	case head+tail >= f.Length():
		return nil
	}
	if _, err := os.Stat(path); os.IsNotExist(err) {
		return nil
	}
	return punchHole(path, head, f.Length()-head-tail)
}

func (e *Engine) freeWaiting(en *entry) {
	e.mu.Lock()
	waiting := slices.Collect(maps.Keys(en.freeing))
	e.mu.Unlock()
	if len(waiting) == 0 || en.t.Info() == nil || e.folderAway() {
		return
	}
	freed := false
	for _, i := range waiting {
		freed = e.freeWaitingFile(en, i) || freed
	}
	if freed {
		e.saveSession()
	}
}

func (e *Engine) freeWaitingFile(en *entry, i int) bool {
	en.files.Lock()
	defer en.files.Unlock()
	e.mu.Lock()
	whole, waits := en.freeing[i]
	e.mu.Unlock()
	if !waits {
		return false
	}
	f, err := e.fileOf(en, i)
	if err == nil {
		if head, tail := e.sharedEdges(en, f); whole && head+tail > 0 {
			return false
		}
		err = e.freeFile(en, i)
	}
	if inUse(err) {
		return false
	}
	unsupported := errors.Is(err, errors.ErrUnsupported)
	e.mu.Lock()
	if unsupported {
		en.freeing[i] = true
	} else {
		delete(en.freeing, i)
	}
	e.mu.Unlock()
	if unsupported {
		return false
	}
	if err != nil {
		e.log.Warn("free a removed episode's file", "name", en.t.Name(), "file", i, "err", err)
		return true
	}
	settle(en, f)
	e.forgetPieces(en, f, true)
	e.log.Info("freed a removed episode's file once it was let go", "name", en.t.Name(), "file", i)
	return true
}

func (e *Engine) sharedEdges(en *entry, f *bt.File) (head, tail int64) {
	info := en.t.Info()
	if info == nil || f.BeginPieceIndex() >= f.EndPieceIndex() {
		return 0, 0
	}
	pieceLen := info.PieceLength
	others := e.wantedBut(en, f)
	first, last := f.BeginPieceIndex(), f.EndPieceIndex()-1
	if sharedPiece(first, others) {
		head = min(f.Length(), int64(first+1)*pieceLen-f.Offset())
	}
	if sharedPiece(last, others) {
		tail = min(f.Length(), f.Offset()+f.Length()-int64(last)*pieceLen)
	}
	return head, tail
}

func (e *Engine) wantedBut(en *entry, f *bt.File) []*bt.File {
	e.mu.Lock()
	defer e.mu.Unlock()
	var others []*bt.File
	for j, g := range en.t.Files() {
		if (en.selected[j] || en.resting[j]) && g != f {
			others = append(others, g)
		}
	}
	return others
}

func (e *Engine) forgetPieces(en *entry, f *bt.File, spareShared bool) error {
	store := e.pieceStore()
	if store == nil {
		return errRestarting
	}
	others := e.wantedBut(en, f)
	var gone []int
	for k := f.BeginPieceIndex(); k < f.EndPieceIndex(); k++ {
		if spareShared && sharedPiece(k, others) {
			continue
		}
		gone = append(gone, k)
	}
	err := markMissing(store, en.t.InfoHash(), gone)
	for _, k := range gone {
		en.t.Piece(k).Reset()
	}
	if err != nil {
		e.log.Error("forget a file's pieces", "name", en.t.Name(), "err", err)
		return errUnwritten
	}
	return nil
}

func markMissing(store storage.PieceCompletion, hash metainfo.Hash, pieces []int) error {
	if s, ok := store.(interface {
		SetIncomplete(metainfo.Hash, []int) error
	}); ok {
		return s.SetIncomplete(hash, pieces)
	}
	for _, k := range pieces {
		if err := store.Set(metainfo.PieceKey{InfoHash: hash, Index: k}, false); err != nil {
			return err
		}
	}
	return nil
}

func sharedPiece(k int, files []*bt.File) bool {
	for _, g := range files {
		if k >= g.BeginPieceIndex() && k < g.EndPieceIndex() {
			return true
		}
	}
	return false
}
