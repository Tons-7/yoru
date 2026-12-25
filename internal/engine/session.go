package engine

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"io/fs"
	"maps"
	"os"
	"path/filepath"
	"slices"
	"strings"

	"golang.org/x/sync/errgroup"

	"yoru/internal/bt"
	"yoru/internal/bt/metainfo"
	"yoru/internal/bt/storage"
	"yoru/internal/torrent"
)

type record struct {
	InfoHash     string   `json:"info_hash"`
	Trackers     []string `json:"trackers,omitempty"`
	OutputFolder string   `json:"output_folder,omitempty"`
	OnlyFiles    []int    `json:"only_files"`
	Resting      []int    `json:"resting,omitempty"`
	Freeing      []int    `json:"freeing,omitempty"`
	Paused       bool     `json:"is_paused"`
	Verify       bool     `json:"verify,omitempty"`
	Top          string   `json:"top,omitempty"`
}

type sessionDoc struct {
	Torrents []record          `json:"torrents"`
	Doomed   map[string]string `json:"doomed,omitempty"`
}

func (e *Engine) saveSession() { e.writeSession(false) }

func (e *Engine) writeSession(last bool) bool {
	e.saveMu.Lock()
	defer e.saveMu.Unlock()
	e.mu.Lock()
	if e.cl == nil || ((e.offline || e.closed) && !last) {
		e.mu.Unlock()
		return false
	}
	doc, withInfo := e.sessionLocked()
	e.mu.Unlock()

	for _, t := range withInfo {
		if e.kept[t.InfoHash()] {
			continue
		}
		path := filepath.Join(e.opts.SessionDir, t.InfoHash().HexString()+".torrent")
		if !exists(path) {
			if err := writeMetainfo(path, t.Metainfo()); err != nil {
				e.log.Warn("save torrent metainfo", "hash", t.InfoHash().HexString(), "err", err)
				continue
			}
		}
		e.kept[t.InfoHash()] = true
	}

	body, err := json.MarshalIndent(doc, "", "  ")
	if err == nil {
		err = writeAtomic(sessionFile(e.opts.SessionDir), body)
	}
	if err != nil {
		e.log.Warn("save torrent session", "err", err)
		return false
	}
	return true
}

func (e *Engine) sessionLocked() (sessionDoc, []*bt.Torrent) {
	var doc sessionDoc
	var withInfo []*bt.Torrent
	for _, en := range e.byID {
		r := record{InfoHash: en.t.InfoHash().HexString(), Trackers: en.trackers, Paused: en.paused,
			Verify: en.verifying || e.crashPending[en.t.InfoHash()]}
		if info := en.t.Info(); info != nil {
			r.Top = e.names.top(info.BestName(), en.t.InfoHash())
		} else if top, ok := e.names.claimed(en.t.InfoHash()); ok {
			r.Top = top
		}
		for i, on := range en.selected {
			if on {
				r.OnlyFiles = append(r.OnlyFiles, i)
			}
		}
		slices.Sort(r.OnlyFiles)
		r.Resting = slices.Sorted(maps.Keys(en.resting))
		r.Freeing = slices.Sorted(maps.Keys(en.freeing))
		doc.Torrents = append(doc.Torrents, r)
		if en.t.Info() != nil {
			withInfo = append(withInfo, en.t)
		}
	}
	for path, d := range e.doomed {
		if doc.Doomed == nil {
			doc.Doomed = map[string]string{}
		}
		doc.Doomed[path] = d.folder
	}
	slices.SortFunc(doc.Torrents, func(a, b record) int { return strings.Compare(a.InfoHash, b.InfoHash) })
	return doc, withInfo
}

func writeMetainfo(path string, mi metainfo.MetaInfo) error {
	var body bytes.Buffer
	if err := mi.Write(&body); err != nil {
		return err
	}
	return writeAtomic(path, body.Bytes())
}

func writeAtomic(path string, body []byte) error {
	tmp := path + ".tmp"
	f, err := os.OpenFile(tmp, os.O_CREATE|os.O_TRUNC|os.O_WRONLY, 0o644)
	if err != nil {
		return err
	}
	_, err = f.Write(body)
	if err == nil {
		err = f.Sync()
	}
	if cerr := f.Close(); err == nil {
		err = cerr
	}
	if err == nil {
		err = os.Rename(tmp, path)
	}
	if err != nil {
		os.Remove(tmp)
	}
	return err
}

func (e *Engine) restore() error {
	e.mu.Lock()
	carry := e.carry
	e.carry = nil
	e.mu.Unlock()
	doc, err := readSession(e.opts.SessionDir)
	if carry != nil {
		doc, err = *carry, nil
	}
	switch {
	case errors.Is(err, fs.ErrNotExist):
		if savedTorrents(e.opts.SessionDir) {
			doc = e.rebuildSession()
			e.log.Warn("torrent session missing; rebuilt from the saved torrents", "torrents", len(doc.Torrents))
		}
	case err != nil:
		var pathErr *fs.PathError
		if errors.As(err, &pathErr) {
			return err
		}
		doc = e.rebuildSession()
		e.log.Warn("torrent session unreadable; rebuilt from the saved torrents", "err", err, "torrents", len(doc.Torrents))
	}

	e.saveMu.Lock()
	clear(e.kept)
	e.saveMu.Unlock()
	hashes := make([]metainfo.Hash, len(doc.Torrents))
	for i, r := range doc.Torrents {
		if err := hashes[i].FromHexString(strings.ToLower(r.InfoHash)); err != nil {
			e.log.Warn("restore torrent: bad info hash", "hash", r.InfoHash, "err", err)
			hashes[i] = metainfo.Hash{}
			continue
		}
		if r.Top != "" {
			e.names.claim(hashes[i], r.Top)
		}
	}
	for i, r := range doc.Torrents {
		hash := hashes[i]
		if hash.IsZero() {
			continue
		}
		path := filepath.Join(e.opts.SessionDir, hash.HexString()+".torrent")
		if r.Top == "" && exists(path) {
			e.names.claim(hash, "")
		}
		var t *bt.Torrent
		mi, err := metainfo.LoadFromFile(path)
		if err == nil {
			var spec *bt.TorrentSpec
			if spec, err = bt.TorrentSpecFromMetaInfoErr(mi); err == nil {
				if t, _, err = e.cl.AddTorrentSpec(spec); err != nil {
					e.log.Warn("restore torrent from its metainfo; asking the swarm", "hash", r.InfoHash, "err", err)
					t = nil
				}
			}
		}
		if t == nil {
			var pathErr *fs.PathError
			if !errors.As(err, &pathErr) {
				os.Remove(path)
			}
			magnet := (&metainfo.Magnet{InfoHash: hash, Trackers: r.Trackers}).String()
			if t, err = e.cl.AddMagnet(magnet); err != nil {
				e.log.Warn("restore torrent", "hash", r.InfoHash, "err", err)
				continue
			}
		}
		t.DisallowDataDownload()
		e.added(t)

		e.mu.Lock()
		en := e.track(t, r.Trackers)
		for _, i := range r.OnlyFiles {
			en.selected[i] = true
		}
		for _, i := range r.Resting {
			en.resting[i] = true
		}
		for _, i := range r.Freeing {
			en.freeing[i] = false
		}
		en.paused = r.Paused
		en.verifying = r.Verify
		if e.unclean && !e.crashChecked[hash] {
			if e.crashPending == nil {
				e.crashPending = map[metainfo.Hash]bool{}
			}
			e.crashPending[hash] = true
		}
		e.mu.Unlock()
		go e.resume(en)
	}
	for path, folder := range doc.Doomed {
		e.mu.Lock()
		_, known := e.doomed[path]
		e.mu.Unlock()
		if !known && torrent.Within(e.opts.CacheDir, path) && torrent.Within(e.opts.CacheDir, folder) {
			e.doom(path, folder, nil)
		}
	}
	e.saveSession()
	return nil
}

func (e *Engine) resume(en *entry) {
	select {
	case <-en.t.GotInfo():
	case <-en.t.Closed():
		return
	}
	e.migrateLegacyNames(en.t)
	e.forgetMissing(en.t)
	e.mu.Lock()
	unclean, selected := e.firstSinceCrashLocked(en.t.InfoHash()), maps.Clone(en.selected)
	maps.Copy(selected, en.resting)
	e.mu.Unlock()
	recheck := unclean && !verified(en.t, selected)
	e.mu.Lock()
	en.verifying = en.verifying || recheck
	verify := en.verifying
	e.mu.Unlock()
	if verify {
		err := verifyUnfinished(context.Background(), en.t, selected)
		e.mu.Lock()
		en.verifying = false
		if err != nil && !errors.Is(err, context.Canceled) {
			en.err = "checking data on disk: " + err.Error()
		}
		e.mu.Unlock()
		e.log.Info("checked carried-over download", "hash", en.t.InfoHash().HexString(), "done", en.t.BytesCompleted())
		e.saveSession()
	}
	e.apply(en)
}

func verifyUnfinished(ctx context.Context, t *bt.Torrent, selected map[int]bool) error {
	seen := map[int]bool{}
	g, ctx := errgroup.WithContext(ctx)
	g.SetLimit(8)
	for i, f := range t.Files() {
		if !selected[i] || f.BytesCompleted() >= f.Length() {
			continue
		}
		for k := f.BeginPieceIndex(); k < f.EndPieceIndex(); k++ {
			if seen[k] {
				continue
			}
			seen[k] = true
			g.Go(func() error { return t.Piece(k).VerifyDataContext(ctx) })
		}
	}
	return g.Wait()
}

func (e *Engine) firstSinceCrashLocked(hash metainfo.Hash) bool {
	if !e.unclean || e.crashChecked[hash] {
		return false
	}
	if e.crashChecked == nil {
		e.crashChecked = map[metainfo.Hash]bool{}
	}
	e.crashChecked[hash] = true
	delete(e.crashPending, hash)
	return true
}

func (e *Engine) rebuildSession() sessionDoc {
	var doc sessionDoc
	path := sessionFile(e.opts.SessionDir)
	os.Rename(path, path+".bad")
	entries, _ := os.ReadDir(e.opts.SessionDir)
	store := e.pieceStore()
	var kept []*saved
	owner := map[string]*saved{}
	for _, d := range entries {
		name := d.Name()
		if !strings.HasSuffix(name, ".torrent") {
			continue
		}
		mi, err := metainfo.LoadFromFile(filepath.Join(e.opts.SessionDir, name))
		if err != nil {
			continue
		}
		info, err := mi.UnmarshalInfo()
		if err != nil || info.Validate() != nil {
			continue
		}
		s := &saved{info: &info, hash: mi.HashInfoBytes()}
		s.readPieces(store)
		kept = append(kept, s)
		plain := safeName(info.BestName())
		if exists(filepath.Join(e.opts.CacheDir, suffixed(plain, s.hash))) {
			continue
		}
		if best := owner[strings.ToLower(plain)]; best == nil || s.done > best.done {
			owner[strings.ToLower(plain)] = s
		}
	}
	for _, s := range kept {
		name := s.info.BestName()
		r := record{InfoHash: s.hash.HexString(), Paused: true}
		own, tagged := safeName(name), suffixed(safeName(name), s.hash)
		pack := packParts(s.info)
		places := []struct {
			dir, top string
			safe     bool
		}{{tagged, tagged, true}, {own, own, true}, {name, own, false}}
		if o := owner[strings.ToLower(own)]; o != nil && o != s {
			places = places[:1]
			r.Top = tagged
		}
		for _, at := range places {
			for i, fi := range s.info.UpvertedFiles() {
				path := filepath.Join(e.opts.CacheDir, at.dir)
				if parts := fi.BestPath(); s.info.IsDir() && at.safe {
					path = filepath.Join(append([]string{path}, pack[pathKey(parts)]...)...)
				} else if s.info.IsDir() {
					path = filepath.Join(append([]string{path}, parts...)...)
				}
				if st, err := os.Stat(path); err == nil && st.Size() > 0 && s.wanted(fi, st.Size()) {
					r.OnlyFiles = append(r.OnlyFiles, i)
				}
			}
			if len(r.OnlyFiles) > 0 {
				if at.top != name {
					r.Top = at.top
				}
				break
			}
		}
		doc.Torrents = append(doc.Torrents, r)
	}
	return doc
}

type saved struct {
	info  *metainfo.Info
	hash  metainfo.Hash
	have  []bool
	known bool
	done  int
}

func (s *saved) readPieces(store storage.PieceCompletion) {
	s.have = make([]bool, s.info.NumPieces())
	if store == nil {
		return
	}
	for i := range s.have {
		c, err := store.Get(metainfo.PieceKey{InfoHash: s.hash, Index: i})
		if err != nil || !c.Ok {
			continue
		}
		s.known = true
		if c.Complete {
			s.have[i] = true
			s.done++
		}
	}
}

func (s *saved) wanted(fi metainfo.FileInfo, size int64) bool {
	if !s.known {
		return true
	}
	pieceLen, end := s.info.PieceLength, fi.TorrentOffset+fi.Length
	first, last := int((fi.TorrentOffset+pieceLen-1)/pieceLen), int(end/pieceLen)
	if end == s.info.TotalLength() {
		last = len(s.have)
	}
	if first >= last {
		return size >= fi.Length
	}
	return slices.Contains(s.have[first:min(last, len(s.have))], true)
}

func savedTorrents(dir string) bool {
	m, _ := fs.Glob(os.DirFS(dir), "*.torrent")
	return len(m) > 0
}

func readSession(dir string) (sessionDoc, error) {
	var doc sessionDoc
	body, err := os.ReadFile(sessionFile(dir))
	if err != nil {
		return doc, err
	}
	return doc, json.Unmarshal(body, &doc)
}
