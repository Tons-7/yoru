package engine

import (
	"context"
	"errors"
	"fmt"
	"io/fs"
	"maps"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"syscall"
	"time"

	"yoru/internal/bt"
	"yoru/internal/bt/metainfo"
	"yoru/internal/bt/storage"

	"yoru/internal/torrent"
)

func hashOf(magnet string) (metainfo.Hash, []string, error) {
	m, err := metainfo.ParseMagnetUri(strings.TrimSpace(magnet))
	if err != nil {
		return metainfo.Hash{}, nil, err
	}
	return m.InfoHash, m.Trackers, nil
}

func (e *Engine) awaitInfo(ctx context.Context, t *bt.Torrent) error {
	select {
	case <-t.GotInfo():
		return nil
	case <-t.Closed():
		return errRestarting
	case <-ctx.Done():
		return fmt.Errorf("metadata: %w", ctx.Err())
	}
}

func (e *Engine) lockUnlessRemoving(ctx context.Context, hash metainfo.Hash) error {
	for {
		e.mu.Lock()
		gone := e.removing[hash]
		if gone == nil {
			return nil
		}
		e.mu.Unlock()
		select {
		case <-gone:
		case <-ctx.Done():
			return ctx.Err()
		}
	}
}

func (e *Engine) inspect(ctx context.Context, magnet string) (torrent.Detail, error) {
	hash, _, err := hashOf(magnet)
	if err != nil {
		return torrent.Detail{}, err
	}
	if err := e.lockUnlessRemoving(ctx, hash); err != nil {
		return torrent.Detail{}, err
	}
	if e.offline {
		e.mu.Unlock()
		return torrent.Detail{}, errRestarting
	}
	if en, ok := e.byHash[hash]; ok {
		e.mu.Unlock()
		if err := e.awaitInfo(ctx, en.t); err != nil {
			return torrent.Detail{}, err
		}
		return e.detail(en), nil
	}
	in, ok := e.inspected[hash]
	if !ok {
		t, err := e.cl.AddMagnet(magnet)
		if err != nil {
			e.mu.Unlock()
			return torrent.Detail{}, err
		}
		if en := e.entryOfLocked(hash, t); en != nil {
			e.mu.Unlock()
			if err := e.awaitInfo(ctx, t); err != nil {
				return torrent.Detail{}, err
			}
			return e.detail(en), nil
		}
		t.DisallowDataDownload()
		e.added(t)
		in = &inspection{t: t}
		e.inspected[hash] = in
	}
	in.expires = time.Now().Add(inspectionTTL)
	e.mu.Unlock()
	if !ok {
		e.refocus()
	}

	if err := e.awaitInfo(ctx, in.t); err != nil {
		return torrent.Detail{}, err
	}
	e.mu.Lock()
	en := e.entryOfLocked(hash, in.t)
	if en == nil {
		for _, f := range in.t.Files() {
			f.SetPriority(bt.PiecePriorityNone)
		}
	}
	e.mu.Unlock()
	if en != nil {
		return e.detail(en), nil
	}
	return detailOf(in.t, e.names, nil), nil
}

func (e *Engine) entryOfLocked(hash metainfo.Hash, t *bt.Torrent) *entry {
	if en, ok := e.byHash[hash]; ok {
		return en
	}
	for _, en := range e.byID {
		if en.t == t {
			return en
		}
	}
	return nil
}

func (e *Engine) add(ctx context.Context, magnet, only string) (*entry, error) {
	hash, trackers, err := hashOf(magnet)
	if err != nil {
		return nil, err
	}
	var pattern *regexp.Regexp
	if only != "" {
		if pattern, err = regexp.Compile(only); err != nil {
			return nil, fmt.Errorf("only_files_regex: %w", err)
		}
	}

	if err := e.lockUnlessRemoving(ctx, hash); err != nil {
		return nil, err
	}
	if e.offline {
		e.mu.Unlock()
		return nil, errRestarting
	}
	en, ok := e.byHash[hash]
	if !ok {
		var t *bt.Torrent
		if in, inspected := e.inspected[hash]; inspected {
			t = in.t
			delete(e.inspected, hash)
		} else if t, err = e.cl.AddMagnet(magnet); err != nil {
			e.mu.Unlock()
			return nil, err
		} else {
			e.added(t)
		}
		if en = e.entryOfLocked(hash, t); en != nil {
			ok = true
		} else {
			en = e.track(t, trackers)
			e.firstSinceCrashLocked(hash)
		}
	}
	e.mu.Unlock()
	if !ok {
		e.refocus()
	}

	if err := e.awaitInfo(ctx, en.t); err != nil {
		return nil, err
	}
	if !ok {
		e.forgetMissing(en.t)
	}
	en.files.Lock()
	e.mu.Lock()
	for i, f := range en.t.Files() {
		if pattern == nil || pattern.MatchString(fileName(en.t, f)) {
			en.take(i)
		}
	}
	e.mu.Unlock()
	en.files.Unlock()
	e.apply(en)
	e.refocus()
	e.saveSession()
	return en, nil
}

func (e *Engine) forgetMissing(t *bt.Torrent) {
	pieces := e.pieceStore()
	if pieces == nil {
		return
	}
	var gone []int
	for _, f := range t.Files() {
		if !e.fileGone(t, f) {
			continue
		}
		for i := f.BeginPieceIndex(); i < f.EndPieceIndex(); i++ {
			gone = append(gone, i)
		}
	}
	if err := markMissing(pieces, t.InfoHash(), slices.Compact(gone)); err != nil {
		e.log.Warn("forget missing files", "name", t.Name(), "err", err)
	}
}

func (e *Engine) fileGone(t *bt.Torrent, f *bt.File) bool {
	if f.Length() == 0 || strings.Contains(f.FileInfo().Attr, "p") {
		return false
	}
	if _, err := os.Stat(e.names.filePath(t, f)); !os.IsNotExist(err) {
		return false
	}
	_, err := os.Stat(e.opts.CacheDir)
	return err == nil
}

func (e *Engine) pieceStore() storage.PieceCompletion {
	e.mu.Lock()
	defer e.mu.Unlock()
	return e.pieces
}

func (e *Engine) track(t *bt.Torrent, trackers []string) *entry {
	id := e.keepIDs[t.InfoHash()]
	if id == 0 {
		id = e.nextID
		e.nextID++
	}
	en := &entry{id: id, t: t, trackers: trackers, selected: map[int]bool{}, resting: map[int]bool{}, freeing: map[int]bool{},
		lead: -1, first: -1}
	e.byID[en.id] = en
	e.byHash[t.InfoHash()] = en
	if len(trackers) > 0 {
		t.AddTrackers([][]string{trackers})
	}
	t.SetOnWriteChunkError(func(err error) { e.writeFailed(en, err) })
	return en
}

func (e *Engine) vanished(hash metainfo.Hash, first, last int) {
	e.mu.Lock()
	en, ok := e.byHash[hash]
	e.mu.Unlock()
	if !ok || en.t.Info() == nil {
		return
	}
	e.log.Info("a downloaded file was deleted outside Yoru; its pieces download again", "torrent", en.t.Name())
	for i := first; i <= last && i < en.t.NumPieces(); i++ {
		en.t.Piece(i).Reset()
	}
}

func (e *Engine) driveBack(entries []*entry) {
	if !e.away.Load() {
		return
	}
	if _, err := os.Stat(e.opts.CacheDir); err != nil {
		return
	}
	e.away.Store(false)
	store := e.pieceStore()
	if store == nil {
		return
	}
	for _, en := range entries {
		if en.t.Info() == nil {
			continue
		}
		for i := range en.t.NumPieces() {
			c, err := store.Get(metainfo.PieceKey{InfoHash: en.t.InfoHash(), Index: i})
			if p := en.t.Piece(i); err == nil && c.Ok && c.Complete && !p.State().Complete {
				p.UpdateCompletion()
			}
		}
	}
}

const writeRetry = time.Minute

func (e *Engine) writeFailed(en *entry, err error) {
	if errors.Is(err, errStorageClosed) {
		return
	}
	en.applying.Lock()
	defer en.applying.Unlock()
	if badName(err) || refusedName(err) {
		e.mu.Lock()
		first := en.err == ""
		en.err, en.refused = "A file name in this release can't be saved on this drive", true
		e.mu.Unlock()
		if first {
			e.log.Error("chunk write failed on a file name the drive refuses", "torrent", en.t.Name(), "err", err)
		}
		en.t.DisallowDataDownload()
		return
	}
	e.mu.Lock()
	first := en.writeErr == ""
	en.writeErr = "can't write the download to disk: " + err.Error()
	en.writeErrAt = time.Now()
	e.mu.Unlock()
	if first {
		e.log.Error("chunk write failed; downloading stopped until it can retry", "torrent", en.t.Name(), "err", err)
	}
	en.t.DisallowDataDownload()
}

func refusedName(err error) bool {
	at, ok := errors.AsType[*fs.PathError](err)
	return ok && (at.Op == "open" || at.Op == "mkdir") && errors.Is(at.Err, syscall.EINVAL)
}

func (e *Engine) retryWrites(en *entry, now time.Time) {
	en.applying.Lock()
	defer en.applying.Unlock()
	e.mu.Lock()
	due := en.writeErr != "" && now.Sub(en.writeErrAt) >= writeRetry
	if due {
		en.writeErr = ""
	}
	paused := en.paused
	e.mu.Unlock()
	if due && !paused {
		en.t.AllowDataDownload()
	}
}

func (e *Engine) apply(en *entry) {
	if en.t.Info() == nil {
		return
	}
	en.applying.Lock()
	defer en.applying.Unlock()
	e.mu.Lock()
	paused := en.paused
	if !paused {
		en.writeErr = ""
		if en.refused {
			en.err, en.refused = "", false
		}
	}
	e.mu.Unlock()
	e.prioritize(en)
	if paused {
		en.t.DisallowDataDownload()
	} else {
		en.t.AllowDataDownload()
	}
	e.quieten(en)
}

var streamLeads = 2 * time.Minute

func leadFile(files []*bt.File, selected map[int]bool, watched map[int]time.Time, first int, now time.Time) int {
	lowest, chosen, unfinished := -1, -1, 0
	var latest time.Time
	for i, f := range files {
		if !selected[i] || f.BytesCompleted() >= f.Length() {
			continue
		}
		unfinished++
		if lowest < 0 {
			lowest = i
		}
		if at, ok := watched[i]; ok && now.Sub(at) < streamLeads && at.After(latest) {
			chosen, latest = i, at
		}
	}
	switch {
	case unfinished < 2:
		return -1
	case chosen >= 0:
		return chosen
	case first >= 0 && first < len(files) && selected[first] && files[first].BytesCompleted() < files[first].Length():
		return first
	}
	return lowest
}

func (e *Engine) prioritize(en *entry) {
	if en.t.Info() == nil {
		return
	}
	en.prio.Lock()
	defer en.prio.Unlock()
	now := time.Now()
	e.mu.Lock()
	selected := maps.Clone(en.selected)
	paused, first := en.paused, en.first
	watched := maps.Clone(en.streamed)
	for i, n := range en.readers {
		if n > 0 {
			if watched == nil {
				watched = map[int]time.Time{}
			}
			watched[i] = now
		}
	}
	e.mu.Unlock()
	files := en.t.Files()
	lead := -1
	if !paused {
		lead = leadFile(files, selected, watched, first, now)
	}
	for i, f := range files {
		switch {
		case !selected[i] || paused:
			f.SetPriority(bt.PiecePriorityNone)
		case i == lead:
			f.SetPriority(bt.PiecePriorityHigh)
		default:
			f.SetPriority(bt.PiecePriorityNormal)
		}
	}
	e.mu.Lock()
	en.lead = lead
	e.mu.Unlock()
}

func (e *Engine) streaming(en *entry, file int, open bool) {
	e.mu.Lock()
	defer e.mu.Unlock()
	if en.streamed == nil {
		en.streamed = map[int]time.Time{}
	}
	if en.readers == nil {
		en.readers = map[int]int{}
	}
	now := time.Now()
	for i, at := range en.streamed {
		if now.Sub(at) >= streamLeads && en.readers[i] == 0 {
			delete(en.streamed, i)
		}
	}
	en.streamed[file] = now
	if open {
		en.readers[file]++
	} else if en.readers[file]--; en.readers[file] <= 0 {
		delete(en.readers, file)
	}
}

var errNotFirst = errors.New("no file goes first")

func (e *Engine) putFirst(en *entry, i int) error {
	if i >= 0 {
		if _, err := e.fileOf(en, i); err != nil {
			return err
		}
	}
	e.mu.Lock()
	was := en.first
	en.first = i
	e.mu.Unlock()
	if i < 0 && was < 0 {
		return errNotFirst
	}
	e.prioritize(en)
	return nil
}

func (e *Engine) setPaused(en *entry, paused bool) {
	e.mu.Lock()
	en.paused = paused
	e.mu.Unlock()
	e.apply(en)
	e.refocus()
	e.saveSession()
}

func (e *Engine) remove(en *entry, data bool) error {
	if data && e.folderAway() {
		return errAway
	}
	hash := en.t.InfoHash()
	e.mu.Lock()
	if going := e.removing[hash]; going != nil {
		e.mu.Unlock()
		<-going
		return nil
	}
	gone := make(chan struct{})
	e.removing[hash] = gone
	delete(e.byID, en.id)
	delete(e.byHash, hash)
	delete(e.known, hash)
	e.mu.Unlock()
	defer func() {
		e.mu.Lock()
		delete(e.removing, hash)
		e.mu.Unlock()
		close(gone)
	}()

	var paths []string
	var pieces int
	var unlisted string
	if info := en.t.Info(); info != nil && data {
		others := e.held()
		for _, f := range en.t.Files() {
			if p := e.names.filePath(en.t, f); e.names.owns(en.t, p) && !e.names.shared(p, en.t.InfoHash(), others) {
				paths = append(paths, p)
			}
		}
		pieces = info.NumPieces()
	} else if top, ok := e.names.claimed(en.t.InfoHash()); ok && data && safeComponent(top) && !torrent.OwnFolder(top) {
		if p := filepath.Join(e.opts.CacheDir, top); !e.names.shared(p, en.t.InfoHash(), e.held()) {
			unlisted = p
		}
	}
	folder := e.names.folder(en.t)
	en.t.Drop()
	<-en.t.Closed()
	e.refocus()

	e.saveMu.Lock()
	delete(e.kept, hash)
	os.Remove(filepath.Join(e.opts.SessionDir, hash.HexString()+".torrent"))
	e.saveMu.Unlock()
	e.saveSession()
	if !data {
		e.names.forget(hash)
		return nil
	}
	if store := e.pieceStore(); store != nil {
		if f, ok := store.(interface{ Forget(metainfo.Hash) error }); !ok || f.Forget(hash) != nil {
			for i := range pieces {
				store.Set(metainfo.PieceKey{InfoHash: hash, Index: i}, false)
			}
		}
	}
	var failed []string
	doomed := false
	for _, p := range paths {
		switch err := os.Remove(p); {
		case err == nil || os.IsNotExist(err):
		case inUse(err):
			e.doom(p, folder, err)
			doomed = true
		default:
			failed = append(failed, p)
		}
	}
	if doomed {
		e.saveSession()
	}
	if unlisted != "" {
		if err := os.RemoveAll(unlisted); err != nil {
			failed = append(failed, unlisted)
		}
	}
	if base := filepath.Clean(e.opts.CacheDir); folder != base && filepath.Dir(folder) == base && safeComponent(filepath.Base(folder)) {
		removeEmptyDirs(folder)
	}
	e.names.forget(hash)
	if len(failed) > 0 {
		return fmt.Errorf("could not remove %s", strings.Join(failed, ", "))
	}
	return nil
}

const doomedFor = 30 * time.Minute

type doomedFile struct {
	folder string
	until  time.Time
}

func (e *Engine) doom(path, folder string, err error) {
	e.log.Info("a deleted download's file is still open; removing it once released", "path", path, "err", err)
	e.mu.Lock()
	defer e.mu.Unlock()
	if e.doomed == nil {
		e.doomed = map[string]doomedFile{}
	}
	e.doomed[path] = doomedFile{folder: folder, until: time.Now().Add(doomedFor)}
}

func (e *Engine) reap(now time.Time) {
	e.mu.Lock()
	doomed, closed := maps.Clone(e.doomed), e.closed
	e.mu.Unlock()
	if closed || len(doomed) == 0 || e.folderAway() {
		return
	}
	settled := false
	defer func() {
		if settled {
			e.saveSession()
		}
	}()
	held := e.held()
	for path, d := range doomed {
		if e.names.shared(path, metainfo.Hash{}, held) {
			if en, i, choosing := e.unwanted(path); choosing || en != nil && e.deleteFile(en, i) != nil {
				if !now.After(d.until) {
					continue
				}
			}
		} else {
			switch err := os.Remove(path); {
			case err == nil || os.IsNotExist(err):
				e.log.Info("removed a deleted download's file once it was released", "path", path)
				if d.folder != filepath.Clean(e.opts.CacheDir) {
					removeEmptyDirs(d.folder)
				}
			case now.After(d.until):
				e.log.Warn("a deleted download's file stayed open; it is left on disk", "path", path, "err", err)
			default:
				continue
			}
		}
		e.mu.Lock()
		delete(e.doomed, path)
		e.mu.Unlock()
		settled = true
	}
}

func (e *Engine) unwanted(path string) (en *entry, file int, choosing bool) {
	e.mu.Lock()
	entries := slices.Collect(maps.Values(e.byID))
	e.mu.Unlock()
	for _, en := range entries {
		if en.t.Info() == nil {
			continue
		}
		for i, f := range en.t.Files() {
			if !samePath(e.names.filePath(en.t, f), path) {
				continue
			}
			e.mu.Lock()
			defer e.mu.Unlock()
			if len(en.selected)+len(en.resting) == 0 {
				return nil, 0, true
			}
			if en.selected[i] || en.resting[i] {
				return nil, 0, false
			}
			return en, i, false
		}
	}
	return nil, 0, false
}

func (e *Engine) held() []*bt.Torrent {
	e.mu.Lock()
	defer e.mu.Unlock()
	out := make([]*bt.Torrent, 0, len(e.byID))
	for _, en := range e.byID {
		out = append(out, en.t)
	}
	return out
}

func removeEmptyDirs(dir string) {
	entries, err := os.ReadDir(dir)
	if err != nil {
		return
	}
	for _, d := range entries {
		if d.IsDir() {
			removeEmptyDirs(filepath.Join(dir, d.Name()))
		}
	}
	os.Remove(dir)
}

func fileName(t *bt.Torrent, f *bt.File) string {
	parts := components(t, f)
	return strings.Join(parts, "/")
}

func components(t *bt.Torrent, f *bt.File) []string {
	info := t.Info()
	if !info.IsDir() {
		return []string{info.BestName()}
	}
	fi := f.FileInfo()
	return slices.Clone(fi.BestPath())
}

func diskComponents(t *bt.Torrent, f *bt.File, names *layout) []string {
	info := t.Info()
	if !info.IsDir() {
		return []string{names.top(info.BestName(), t.InfoHash())}
	}
	return names.parts(info, t.InfoHash(), f.FileInfo())
}

func (e *Engine) detail(en *entry) torrent.Detail {
	e.mu.Lock()
	selected := maps.Clone(en.selected)
	e.mu.Unlock()
	return detailOf(en.t, e.names, selected)
}

func detailOf(t *bt.Torrent, names *layout, selected map[int]bool) torrent.Detail {
	d := torrent.Detail{InfoHash: t.InfoHash().HexString(), Name: t.Name(), OutputFolder: names.folder(t)}
	if t.Info() == nil {
		return d
	}
	for i, f := range t.Files() {
		d.Files = append(d.Files, torrent.File{
			Name:       fileName(t, f),
			Components: diskComponents(t, f, names),
			Length:     f.Length(),
			Included:   selected[i],
		})
	}
	return d
}

func (e *Engine) stats(en *entry) torrent.Stats {
	var s torrent.Stats
	e.mu.Lock()
	selected := maps.Clone(en.selected)
	paused, verifying := en.paused, en.verifying
	s.Error, s.Warning = en.err, en.writeErr
	if en.lead >= 0 {
		lead := en.lead
		s.Lead = &lead
	}
	if en.first >= 0 {
		first := en.first
		s.First = &first
	}
	e.mu.Unlock()

	switch {
	case en.t.Info() == nil || verifying:
		s.State = "initializing"
	case paused:
		s.State = "paused"
	default:
		s.State = "live"
	}
	if en.t.Info() != nil {
		for i, f := range en.t.Files() {
			done := f.BytesCompleted()
			s.FileProgress = append(s.FileProgress, done)
			s.FileIncluded = append(s.FileIncluded, selected[i])
			if selected[i] {
				s.ProgressBytes += done
				s.TotalBytes += f.Length()
			}
		}
		s.Finished = s.TotalBytes > 0 && s.ProgressBytes >= s.TotalBytes && verified(en.t, selected)
	}

	ts := en.t.Stats()
	fetched := ts.BytesReadUsefulData.Int64()
	now := time.Now()
	e.mu.Lock()
	if !en.lastAt.IsZero() {
		if dt := now.Sub(en.lastAt).Seconds(); dt >= 1 {
			en.mibps = float64(fetched-en.lastBytes) / (1 << 20) / dt
			en.lastBytes, en.lastAt = fetched, now
		}
	} else {
		en.lastBytes, en.lastAt = fetched, now
	}
	speed := en.mibps
	e.mu.Unlock()

	if s.State == "live" {
		live := &torrent.Live{}
		live.DownloadSpeed.Mbps = speed
		live.Snapshot.FetchedBytes = ts.BytesReadData.Int64()
		live.Snapshot.UsefulBytes = fetched
		live.Snapshot.PeerStats.Live = ts.ActivePeers
		s.Live = live
	}
	return s
}

func verified(t *bt.Torrent, selected map[int]bool) bool {
	for i, f := range t.Files() {
		if !selected[i] {
			continue
		}
		for _, p := range f.State() {
			if !p.Complete {
				return false
			}
		}
	}
	return true
}

func fileRanges(f *bt.File) torrent.FileRanges {
	out := torrent.FileRanges{Length: f.Length(), Ranges: []torrent.ByteRange{}}
	var at int64
	for _, p := range f.State() {
		if p.Complete {
			if n := len(out.Ranges); n > 0 && out.Ranges[n-1].To == at {
				out.Ranges[n-1].To += p.Bytes
			} else {
				out.Ranges = append(out.Ranges, torrent.ByteRange{From: at, To: at + p.Bytes})
			}
		}
		at += p.Bytes
	}
	return out
}
