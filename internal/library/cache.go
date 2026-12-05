package library

import (
	"cmp"
	"context"
	"errors"
	"fmt"
	"io/fs"
	"log/slog"
	"os"
	"path/filepath"
	"runtime"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"

	"golang.org/x/text/unicode/norm"

	"yoru/internal/store"
	"yoru/internal/torrent"
)

type Cache struct {
	store   *store.Store
	torrent *torrent.Client
	dir     string
	log     *slog.Logger

	mu     sync.Mutex
	absent map[string]*absence

	progress map[string]mark

	seen map[string]time.Time

	undoable map[int]time.Time

	claimed func(hash string) bool

	protected []string

	sweeping sync.Mutex
	deleting sync.Mutex
}

func (c *Cache) WithProtected(dirs ...string) *Cache {
	for _, d := range dirs {
		if abs, err := filepath.Abs(d); err == nil {
			c.protected = append(c.protected, abs)
		}
	}
	return c
}

func (c *Cache) isProtected(path string) bool {
	for _, p := range c.protected {
		if torrent.Within(path, p) {
			return true
		}
	}
	return false
}

func (c *Cache) WithClaimed(claimed func(hash string) bool) *Cache {
	c.claimed = claimed
	return c
}

type mark struct {
	bytes int64
	since time.Time
}

var stalledAfter = 12 * time.Hour

var adoptAfter = 2 * time.Minute

func (c *Cache) watch(hash string, bytes int64, done bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	hash = strings.ToLower(hash)
	if done {
		delete(c.progress, hash)
		return
	}
	if m, ok := c.progress[hash]; ok && m.bytes == bytes {
		return
	}
	c.progress[hash] = mark{bytes: bytes, since: time.Now()}
}

func (c *Cache) unwatch(hash string) {
	c.mu.Lock()
	delete(c.progress, strings.ToLower(hash))
	c.mu.Unlock()
}

func (c *Cache) stalled() map[string]bool {
	c.mu.Lock()
	defer c.mu.Unlock()
	out := map[string]bool{}
	for hash, m := range c.progress {
		if time.Since(m.since) >= stalledAfter {
			out[hash] = true
		}
	}
	return out
}

type absence struct {
	count int
	since time.Time
}

func NewCache(s *store.Store, tc *torrent.Client, dir string, log *slog.Logger) *Cache {
	if abs, err := filepath.Abs(dir); err == nil {
		dir = abs
	}
	return &Cache{store: s, torrent: tc, dir: dir, log: log,
		absent: map[string]*absence{}, progress: map[string]mark{}}
}

func (c *Cache) owns(d torrent.Detail) bool {
	return torrent.Within(c.dir, d.OutputFolder)
}

type SweepReport struct {
	Before  int64 `json:"before"`
	After   int64 `json:"after"`
	Budget  int64 `json:"budget"`
	Evicted int   `json:"evicted"`
	Freed   int64 `json:"freed"`
}

func (c *Cache) Tidy(ctx context.Context) (SweepReport, error) {
	if _, err := c.AutoDelete(ctx, 0); err != nil {
		c.log.Warn("auto-delete watched", "err", err)
	}
	return c.Sweep(ctx)
}

func (c *Cache) Sweep(ctx context.Context) (SweepReport, error) {
	c.sweeping.Lock()
	defer c.sweeping.Unlock()
	if err := c.refresh(ctx); err != nil {
		c.log.Warn("refresh cache sizes", "err", err)
	}
	if eps, err := c.store.SupersededEpisodes(ctx); err == nil {
		for _, ep := range eps {
			dropSuperseded(ctx, c.store, c.torrent, c.log, ep.AnimeID, ep.EpKey)
		}
	}

	c.pruneThumbs(ctx)

	usage, err := c.store.CacheUsage(ctx)
	if err != nil {
		return SweepReport{}, err
	}

	rep := SweepReport{Before: usage.Bytes, After: usage.Bytes, Budget: usage.Budget}
	if usage.Budget <= 0 || usage.Bytes <= usage.Budget {
		return rep, nil
	}
	order := slices.DeleteFunc(evictionOrder(usage.Entries, c.stalled(), c.lastPlayed(ctx)), c.fetching)
	freed := torrentBytes(usage.Entries)
	if keptBytes(usage.Entries) > usage.Budget {
		return rep, nil
	}
	c.evictDownTo(ctx, &rep, usage.Budget, order, freed)

	if rep.Evicted > 0 {
		c.log.Info("cache swept",
			"evicted", rep.Evicted,
			"freedMB", rep.Freed>>20,
			"usedMB", rep.After>>20,
			"budgetMB", usage.Budget>>20)
	}
	return rep, nil
}

const (
	thumbsSettle = time.Hour
	thumbsKeep   = 30 * 24 * time.Hour
)

func (c *Cache) pruneThumbs(ctx context.Context) {
	dir := filepath.Join(c.dir, "thumbs")
	entries, err := os.ReadDir(dir)
	if err != nil {
		return
	}
	for _, e := range entries {
		info, err := e.Info()
		if err != nil || !e.IsDir() {
			continue
		}
		age := time.Since(info.ModTime())
		hash, _, keyed := strings.Cut(e.Name(), "-")
		switch {
		case keyed && len(hash) == 40:
			if age < thumbsSettle || c.store.HasTorrent(ctx, hash) {
				continue
			}
		case age < thumbsKeep:
			continue
		}
		os.RemoveAll(filepath.Join(dir, e.Name()))
	}
}

func torrentBytes(entries []store.CacheEntry) map[string]int64 {
	freed := map[string]int64{}
	for _, e := range entries {
		freed[e.InfoHash] += e.Bytes
	}
	return freed
}

func (c *Cache) evictDownTo(ctx context.Context, rep *SweepReport, target int64, order []store.CacheEntry, freed map[string]int64) {
	gone := map[string]bool{}
	for _, e := range order {
		if rep.After <= target {
			break
		}
		if gone[e.InfoHash] || c.inUse(ctx, e.InfoHash) {
			continue
		}
		if err := c.evict(ctx, e); err != nil {
			c.log.Warn("evict", "hash", e.InfoHash, "err", err)
			continue
		}
		gone[e.InfoHash] = true
		rep.Evicted++
		rep.Freed += freed[e.InfoHash]
		rep.After -= freed[e.InfoHash]
	}
}

func (c *Cache) MakeRoom(ctx context.Context, need int64, animeID int) bool {
	c.sweeping.Lock()
	defer c.sweeping.Unlock()

	usage, err := c.store.CacheUsage(ctx)
	if err != nil {
		return false
	}
	target := usage.Budget - need
	if usage.Budget <= 0 || usage.Bytes <= target {
		return true
	}
	watched, err := c.store.WatchedEpisodes(ctx, animeID)
	if err != nil {
		return false
	}

	spared := map[string]bool{}
	for _, e := range usage.Entries {
		if e.AnimeID == nil || *e.AnimeID != animeID {
			continue
		}
		if n, err := strconv.Atoi(e.EpKey); err != nil || !watched[n] {
			spared[e.InfoHash] = true
		}
	}
	freed := torrentBytes(usage.Entries)
	order := slices.DeleteFunc(evictionOrder(usage.Entries, c.stalled(), c.lastPlayed(ctx)), func(e store.CacheEntry) bool {
		return spared[e.InfoHash] || c.fetching(e)
	})
	if usage.Bytes-evictable(order, freed) > target {
		return false
	}

	rep := SweepReport{Before: usage.Bytes, After: usage.Bytes, Budget: usage.Budget}
	c.evictDownTo(ctx, &rep, target, order, freed)
	if rep.Evicted > 0 {
		c.log.Info("cache made room for the next episode",
			"anime", animeID, "evicted", rep.Evicted, "freedMB", rep.Freed>>20, "usedMB", rep.After>>20)
	}
	return rep.After <= target
}

func keptBytes(entries []store.CacheEntry) int64 {
	kept := map[string]bool{}
	for _, e := range entries {
		if e.Kept {
			kept[e.InfoHash] = true
		}
	}
	var total int64
	for _, e := range entries {
		if kept[e.InfoHash] && !e.Kept {
			total += e.Bytes
		}
	}
	return total
}

func evictable(order []store.CacheEntry, freed map[string]int64) int64 {
	var available int64
	counted := map[string]bool{}
	for _, e := range order {
		if !counted[e.InfoHash] {
			counted[e.InfoHash] = true
			available += freed[e.InfoHash]
		}
	}
	return available
}

type episodeRef struct {
	animeID int
	epKey   string
}

func (c *Cache) lastPlayed(ctx context.Context) episodeRef {
	animeID, epKey, ok := c.store.LastPlayed(ctx)
	if !ok {
		return episodeRef{}
	}
	return episodeRef{animeID: animeID, epKey: epKey}
}

func (c *Cache) fetching(e store.CacheEntry) bool {
	return c.claimed != nil && c.claimed(strings.ToLower(e.InfoHash))
}

func (c *Cache) inUse(ctx context.Context, hash string) bool {
	if c.fetching(store.CacheEntry{InfoHash: hash}) {
		return true
	}
	rows, err := c.store.CacheEntries(ctx)
	if err != nil {
		return true
	}
	return slices.ContainsFunc(rows, func(r store.CacheEntry) bool {
		return r.Pinned && strings.EqualFold(r.InfoHash, hash)
	})
}

func evictionOrder(entries []store.CacheEntry, stalled map[string]bool, watching episodeRef) []store.CacheEntry {
	held := map[string]bool{}
	for _, e := range entries {
		inProgress := e.AnimeID != nil && *e.AnimeID == watching.animeID && e.EpKey == watching.epKey
		if e.Pinned || e.Kept || inProgress || (!e.Complete && !stalled[strings.ToLower(e.InfoHash)]) {
			held[e.InfoHash] = true
		}
	}

	var plain, protected []store.CacheEntry
	for _, e := range entries {
		switch {
		case held[e.InfoHash]:
			continue
		case e.Protected:
			protected = append(protected, e)
		default:
			plain = append(plain, e)
		}
	}

	latest := map[string]int64{}
	for _, e := range entries {
		latest[e.InfoHash] = max(latest[e.InfoHash], e.LastPlayed)
	}
	byAge := func(list []store.CacheEntry) {
		slices.SortStableFunc(list, func(a, b store.CacheEntry) int { return cmp.Compare(latest[a.InfoHash], latest[b.InfoHash]) })
	}
	byAge(plain)
	byAge(protected)

	return append(plain, protected...)
}

func (c *Cache) AutoDelete(ctx context.Context, animeID int) (int, error) {
	c.deleting.Lock()
	defer c.deleting.Unlock()
	removed := 0
	if animeID != 0 {
		n, err := c.autoDeleteShow(ctx, animeID)
		if err != nil {
			return n, err
		}
		removed = n
	}
	entries, err := c.store.CacheEntries(ctx)
	if err != nil {
		return removed, err
	}
	others := map[int]bool{}
	for _, e := range entries {
		if e.AnimeID != nil && *e.AnimeID != animeID && *e.AnimeID != 0 {
			others[*e.AnimeID] = true
		}
	}
	for other := range others {
		n, err := c.autoDeleteShow(ctx, other)
		if err != nil {
			c.log.Warn("auto-delete watched", "anime", other, "err", err)
		}
		removed += n
	}
	return removed, nil
}

func (c *Cache) HoldAutoDelete(animeID int, d time.Duration) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.undoable == nil {
		c.undoable = map[int]time.Time{}
	}
	c.undoable[animeID] = time.Now().Add(d)
}

func (c *Cache) autoDeleteHeld(animeID int) bool {
	c.mu.Lock()
	defer c.mu.Unlock()
	until, ok := c.undoable[animeID]
	if ok && !time.Now().Before(until) {
		delete(c.undoable, animeID)
		return false
	}
	return ok
}

func (c *Cache) autoDeleteShow(ctx context.Context, animeID int) (int, error) {
	if c.autoDeleteHeld(animeID) {
		return 0, nil
	}
	prefs, err := c.store.Prefs(ctx, animeID)
	if err != nil {
		return 0, err
	}
	mode := prefs.String("cache.autodelete")
	if mode != "now" && mode != "keep2" {
		return 0, nil
	}
	downloads := prefs.Bool("cache.autodelete_downloads")

	entries, err := c.store.CacheEntries(ctx)
	if err != nil {
		return 0, err
	}
	held := map[string]bool{}
	free := entries[:0:0]
	for _, e := range entries {
		if c.fetching(e) {
			held[e.InfoHash] = true
		} else {
			free = append(free, e)
		}
	}
	going, staying, err := c.goingWatched(ctx, animeID, mode, downloads, free)
	if err != nil || c.autoDeleteHeld(animeID) {
		return 0, err
	}

	removed := 0
	for hash, list := range going {
		if held[hash] {
			continue
		}
		files := map[int]bool{}
		for _, e := range list {
			files[e.FileIndex] = true
		}
		if !staying[hash] && !c.inUse(ctx, hash) && !c.holdsUnrecorded(ctx, hash, files) {
			if err := c.evict(ctx, store.CacheEntry{InfoHash: hash}); err != nil {
				c.log.Warn("auto-delete watched", "hash", hash, "err", err)
				continue
			}
			removed += len(files)
			continue
		}
		if !c.ownedOrGone(ctx, hash) {
			continue
		}
		listed, err := c.store.DownloadFiles(ctx, hash)
		if err != nil {
			continue
		}
		selected := map[int]bool{}
		for _, f := range listed {
			selected[f.FileIndex] = true
		}
		for index := range files {
			if index < 0 || !selected[index] {
				continue
			}
			if _, err := c.RemoveFile(ctx, hash, index); err != nil {
				c.log.Warn("auto-delete a watched episode of a pack", "hash", hash, "file", index, "err", err)
				continue
			}
			removed++
		}
	}
	if removed > 0 {
		c.log.Info("watched episodes removed", "anime", animeID, "count", removed, "rule", mode)
	}
	return removed, nil
}

func (c *Cache) goingWatched(ctx context.Context, animeID int, mode string, downloads bool, entries []store.CacheEntry) (map[string][]store.CacheEntry, map[string]bool, error) {
	watched, err := c.store.WatchedEpisodes(ctx, animeID)
	if err != nil {
		return nil, nil, err
	}
	later, err := c.store.WatchedAfter(ctx, animeID)
	if err != nil {
		return nil, nil, err
	}
	done := func(ep int) bool {
		return watched[ep] && (mode == "now" || (watched[ep+1] && watched[ep+2]) || later[ep] >= 2)
	}
	going := map[string][]store.CacheEntry{}
	staying := map[string]bool{}
	for _, e := range entries {
		ep, err := strconv.Atoi(e.EpKey)
		if e.AnimeID == nil || *e.AnimeID != animeID || err != nil || e.Pinned || (e.Kept && !downloads) || !done(ep) {
			staying[e.InfoHash] = true
			continue
		}
		going[e.InfoHash] = append(going[e.InfoHash], e)
	}
	return going, staying, nil
}

func (c *Cache) WatchedToGo(ctx context.Context, mode string) ([]store.CacheEntry, error) {
	if mode != "now" && mode != "keep2" {
		return nil, nil
	}
	entries, err := c.store.CacheEntries(ctx)
	if err != nil {
		return nil, err
	}
	shows := map[int]bool{}
	for _, e := range entries {
		if e.AnimeID != nil && *e.AnimeID != 0 {
			shows[*e.AnimeID] = true
		}
	}
	var out []store.CacheEntry
	for show := range shows {
		prefs, err := c.store.Prefs(ctx, show)
		if err != nil {
			return nil, err
		}
		own, err := c.store.AnimePrefs(ctx, show)
		if err != nil {
			return nil, err
		}
		rule := mode
		if v, ok := own["cache.autodelete"]; ok && v != "" {
			rule = v
		}
		if rule != "now" && rule != "keep2" {
			continue
		}
		going, _, err := c.goingWatched(ctx, show, rule, prefs.Bool("cache.autodelete_downloads"), entries)
		if err != nil {
			return nil, err
		}
		for _, list := range going {
			out = append(out, list...)
		}
	}
	c.measure(ctx, out)
	return out, nil
}

func (c *Cache) measure(ctx context.Context, entries []store.CacheEntry) {
	if c.torrent == nil {
		return
	}
	live, err := c.torrent.Live(ctx)
	if err != nil {
		return
	}
	progress := map[int][]int64{}
	for i, e := range entries {
		id, ok := live[strings.ToLower(e.InfoHash)]
		if !ok || e.FileIndex < 0 {
			continue
		}
		files, seen := progress[id]
		if !seen {
			if s, err := c.torrent.Stats(ctx, id); err == nil {
				files = s.FileProgress
			}
			progress[id] = files
		}
		if e.FileIndex < len(files) && files[e.FileIndex] > e.Bytes {
			entries[i].Bytes = files[e.FileIndex]
		}
	}
}

func (c *Cache) KeepWatched(ctx context.Context, mode string) (int, bool, error) {
	going, err := c.WatchedToGo(ctx, mode)
	if err != nil {
		return 0, false, err
	}
	if len(going) == 0 {
		return 0, false, nil
	}
	kept := 0
	shows := map[int]bool{}
	for _, e := range going {
		if e.AnimeID != nil {
			shows[*e.AnimeID] = true
		}
		if e.Kept {
			continue
		}
		if _, err := c.store.KeepFile(ctx, e.InfoHash, e.FileIndex, true); err != nil {
			return kept, false, err
		}
		kept++
	}
	const key = "cache.autodelete_downloads"
	stay := false
	if v, err := c.store.Setting(ctx, key); err != nil {
		return kept, false, err
	} else if v == "true" {
		if err := c.store.SetSetting(ctx, key, "false"); err != nil {
			return kept, false, err
		}
		stay = true
	}
	for show := range shows {
		own, err := c.store.AnimePrefs(ctx, show)
		if err != nil {
			return kept, stay, err
		}
		if own[key] == "true" {
			if err := c.store.SetAnimePref(ctx, show, key, "false"); err != nil {
				return kept, stay, err
			}
			stay = true
		}
	}
	return kept, stay, nil
}

func (c *Cache) ownedOrGone(ctx context.Context, hash string) bool {
	id, ok, err := c.findLive(ctx, hash)
	if err != nil {
		return false
	}
	if !ok {
		return true
	}
	d, err := c.torrent.Details(ctx, id)
	return err == nil && c.owns(d)
}

func (c *Cache) holdsUnrecorded(ctx context.Context, hash string, watched map[int]bool) bool {
	id, ok := c.liveID(ctx, hash)
	if !ok {
		return false
	}
	d, err := c.torrent.Details(ctx, id)
	if err != nil {
		return true
	}
	for i, f := range d.Files {
		if f.Included && !watched[i] {
			return true
		}
	}
	return false
}

func dropSuperseded(ctx context.Context, st *store.Store, tc *torrent.Client, log *slog.Logger, animeID int, epKey string) {
	hashes, err := st.Superseded(ctx, animeID, epKey)
	if err != nil {
		return
	}
	files, err := st.SupersededFiles(ctx, animeID, epKey)
	if err != nil || len(hashes)+len(files) == 0 {
		return
	}
	live := map[string]int{}
	if tc != nil {
		l, err := tc.Live(ctx)
		if err != nil {
			return
		}
		live = l
	}
	for _, hash := range hashes {
		if ready, err := st.SupersededReady(ctx, animeID, epKey, hash); err != nil || !ready {
			continue
		}
		if id, ok := live[strings.ToLower(hash)]; ok {
			if !tc.InCache(ctx, id) {
				log.Warn("not deleting a superseded release outside the cache folder", "hash", hash)
				continue
			}
			if err := tc.Delete(ctx, id); err != nil {
				log.Warn("remove superseded release", "hash", hash, "err", err)
				continue
			}
		}
		if err := st.DropTorrentCache(ctx, hash); err != nil {
			log.Warn("forget superseded release", "hash", hash, "err", err)
			continue
		}
		log.Info("superseded release removed", "anime", animeID, "episode", epKey, "hash", hash)
	}
	for _, f := range files {
		id, inEngine := live[strings.ToLower(f.InfoHash)]
		if !inEngine {
			continue
		}
		if ready, err := st.SupersededFileReady(ctx, animeID, epKey, f); err != nil || !ready {
			continue
		}
		if !tc.InCache(ctx, id) {
			log.Warn("not deleting a superseded episode outside the cache folder", "hash", f.InfoHash)
			continue
		}
		if err := tc.DeleteFile(ctx, id, f.FileIndex); err != nil {
			log.Warn("remove a superseded episode from a pack", "hash", f.InfoHash, "file", f.FileIndex, "err", err)
			continue
		}
		if err := st.DropTorrentFile(ctx, f.InfoHash, f.FileIndex); err != nil {
			log.Warn("forget a superseded episode of a pack", "hash", f.InfoHash, "file", f.FileIndex, "err", err)
			continue
		}
		if err := st.DropFileCache(ctx, f.InfoHash, f.FileIndex); err != nil {
			log.Warn("forget a superseded episode's bytes", "hash", f.InfoHash, "file", f.FileIndex, "err", err)
		}
		log.Info("superseded episode removed from a pack the other episodes still use",
			"anime", animeID, "episode", epKey, "hash", f.InfoHash, "file", f.FileIndex)
	}
}

func (c *Cache) Keep(ctx context.Context, infoHash string, kept bool) error {
	found, err := c.store.KeepDownload(ctx, infoHash, kept)
	if err != nil {
		return err
	}
	if !found {
		return fmt.Errorf("no download for %s", infoHash)
	}
	return nil
}

func (c *Cache) Remove(ctx context.Context, infoHash string) (int64, error) {
	entries, err := c.store.CacheEntries(ctx)
	if err != nil {
		return 0, err
	}

	var freed int64
	var found bool
	for _, e := range entries {
		if !strings.EqualFold(e.InfoHash, infoHash) {
			continue
		}
		if e.Pinned {
			return 0, fmt.Errorf("that episode is playing right now")
		}
		freed += e.Bytes
		found = true
	}
	if !found {
		if id, ok := c.liveID(ctx, infoHash); ok {
			d, err := c.torrent.Details(ctx, id)
			if err != nil {
				return 0, err
			}
			if !c.owns(d) {
				return 0, fmt.Errorf("that download is not in Yoru's cache folder")
			}
			return 0, c.torrent.Delete(ctx, id)
		}
		return 0, fmt.Errorf("no download for %s", infoHash)
	}

	return freed, c.evict(ctx, store.CacheEntry{InfoHash: infoHash})
}

func (c *Cache) Clear(ctx context.Context, completedOnly bool) (int, int64, error) {
	entries, err := c.store.CacheEntries(ctx)
	if err != nil {
		return 0, 0, err
	}

	held := map[string]bool{}
	for _, e := range entries {
		if e.Pinned || e.Kept || (completedOnly && !e.Complete) || c.fetching(e) {
			held[strings.ToLower(e.InfoHash)] = true
		}
	}

	var removed int
	var freed int64
	done := map[string]bool{}
	bytes := torrentBytes(entries)

	for _, e := range entries {
		hash := strings.ToLower(e.InfoHash)
		if held[hash] || done[hash] {
			continue
		}
		if err := c.evict(ctx, e); err != nil {
			c.log.Warn("clear download", "hash", hash, "err", err)
			continue
		}
		done[hash] = true
		removed++
		freed += bytes[e.InfoHash]
	}
	return removed, freed, nil
}

func (c *Cache) liveID(ctx context.Context, infoHash string) (int, bool) {
	id, ok, _ := c.findLive(ctx, infoHash)
	return id, ok
}

func (c *Cache) findLive(ctx context.Context, infoHash string) (int, bool, error) {
	if c.torrent == nil {
		return 0, false, nil
	}
	live, err := c.torrent.List(ctx)
	if err != nil {
		return 0, false, err
	}
	for _, t := range live.Torrents {
		if strings.EqualFold(t.InfoHash, infoHash) {
			return t.ID, true, nil
		}
	}
	return 0, false, nil
}

type Progress struct {
	Bytes    int64 `json:"bytes"`
	Total    int64 `json:"total"`
	Finished bool  `json:"finished"`
	Paused   bool  `json:"paused"`

	Checking bool `json:"checking"`

	Mbps  float64 `json:"mbps"`
	Peers int     `json:"peers"`

	Warning string `json:"warning,omitempty"`

	Files    []int64 `json:"-"`
	Included []bool  `json:"-"`
}

func (c *Cache) Pause(ctx context.Context, infoHash string) error {
	return c.setRunning(ctx, infoHash, false)
}

func (c *Cache) Resume(ctx context.Context, infoHash string) error {
	return c.setRunning(ctx, infoHash, true)
}

func (c *Cache) setRunning(ctx context.Context, infoHash string, run bool) error {
	if c.torrent == nil {
		return fmt.Errorf("torrent engine unavailable")
	}

	live, err := c.torrent.Live(ctx)
	if err != nil {
		return err
	}
	id, ok := live[strings.ToLower(infoHash)]
	if !ok {
		return fmt.Errorf("not held by the engine")
	}

	if run {
		return c.torrent.Start(ctx, id)
	}
	return c.torrent.Pause(ctx, id)
}

func (c *Cache) Swarm(ctx context.Context, infoHash string) (mbps float64, peers int) {
	if c.torrent == nil {
		return 0, 0
	}
	id, ok := c.liveID(ctx, infoHash)
	if !ok {
		return 0, 0
	}
	stats, err := c.torrent.Stats(ctx, id)
	if err != nil || stats.Live == nil {
		return 0, 0
	}
	return megabits(stats.Live.DownloadSpeed.Mbps), stats.Live.Snapshot.PeerStats.Live
}

func (c *Cache) Loaded(ctx context.Context, infoHash string, fileIndex int) (torrent.FileRanges, bool) {
	if c.torrent == nil {
		return torrent.FileRanges{}, false
	}
	id, ok := c.liveID(ctx, infoHash)
	if !ok {
		return torrent.FileRanges{}, false
	}
	ranges, err := c.torrent.Ranges(ctx, id, fileIndex)
	return ranges, err == nil
}

func megabits(mibps float64) float64 { return mibps * 8 * 1.048576 }

func (c *Cache) Finished(ctx context.Context, infoHash string) bool {
	if c.torrent == nil {
		return false
	}
	id, ok := c.liveID(ctx, infoHash)
	if !ok {
		return false
	}
	stats, err := c.torrent.Stats(ctx, id)
	return err == nil && stats.Finished
}

func (c *Cache) Downloaded(ctx context.Context, infoHash string) int64 {
	if c.torrent == nil {
		return 0
	}
	live, err := c.torrent.Live(ctx)
	if err != nil {
		return 0
	}
	id, ok := live[strings.ToLower(infoHash)]
	if !ok {
		return 0
	}
	stats, err := c.torrent.Stats(ctx, id)
	if err != nil {
		return 0
	}
	return stats.ProgressBytes
}

func (c *Cache) Progress(ctx context.Context) (map[string]Progress, error) {
	if c.torrent == nil {
		return nil, nil
	}
	live, err := c.torrent.List(ctx)
	if err != nil {
		return nil, err
	}

	out := make(map[string]Progress, len(live.Torrents))
	for _, t := range live.Torrents {
		stats, err := c.torrent.Stats(ctx, t.ID)
		if err != nil {
			continue
		}
		p := Progress{
			Bytes:    stats.ProgressBytes,
			Total:    stats.TotalBytes,
			Finished: stats.Finished,
			Checking: stats.Checking(),

			Paused:  stats.Live == nil && !stats.Finished && !stats.Checking(),
			Warning: stats.Warning,
			Files:   stats.FileProgress,
		}
		if stats.Live != nil {
			p.Mbps = megabits(stats.Live.DownloadSpeed.Mbps)
			p.Peers = stats.Live.Snapshot.PeerStats.Live
		}
		p.Included = stats.FileIncluded
		out[strings.ToLower(t.InfoHash)] = p
	}
	return out, nil
}

const forgetAfter = 2

var forgetAge = 10 * time.Minute

func (c *Cache) missing(hash string) bool {
	c.mu.Lock()
	defer c.mu.Unlock()
	a := c.absent[hash]
	if a == nil {
		a = &absence{since: time.Now()}
		c.absent[hash] = a
	}
	a.count++
	return a.count >= forgetAfter && time.Since(a.since) >= forgetAge
}

func (c *Cache) present(hashes map[string]struct{}) {
	c.mu.Lock()
	defer c.mu.Unlock()
	for hash := range hashes {
		delete(c.absent, hash)
	}
}

func (c *Cache) forgetVanished(ctx context.Context) error {
	live, err := c.torrent.List(ctx)
	if err != nil {
		return err
	}

	held := make(map[string]struct{}, len(live.Torrents))
	for _, t := range live.Torrents {
		held[strings.ToLower(t.InfoHash)] = struct{}{}
	}
	c.present(held)

	entries, err := c.store.CacheEntries(ctx)
	if err != nil {
		return err
	}
	if len(held) == 0 {
		return nil
	}

	gone := map[string][]store.CacheEntry{}
	for _, e := range entries {
		hash := strings.ToLower(e.InfoHash)
		if _, ok := held[hash]; !ok {
			gone[hash] = append(gone[hash], e)
		}
	}

	var dropped int
	for hash, rows := range gone {
		if !c.missing(hash) || c.keptOnDisk(rows) {
			continue
		}
		if err := c.store.DropTorrentCache(ctx, rows[0].InfoHash); err != nil {
			return err
		}
		c.mu.Lock()
		delete(c.absent, hash)
		c.mu.Unlock()
		dropped++
	}
	if dropped > 0 {
		c.log.Info("forgot downloads the engine no longer holds", "count", dropped)
	}
	return nil
}

func (c *Cache) keptOnDisk(rows []store.CacheEntry) bool {
	for _, e := range rows {
		if !e.Kept || e.Name == "" {
			continue
		}
		top := e.Name
		if parts := strings.FieldsFunc(e.Name, func(r rune) bool { return r == '/' || r == '\\' }); len(parts) > 0 {
			top = parts[0]
		}
		names := torrent.DiskNames(top, e.InfoHash)
		if host, ok := torrent.StreamHost(top); ok {
			names = append(names, host)
		}
		for _, n := range names {
			_, err := os.Stat(filepath.Join(c.dir, n))
			if err == nil || !errors.Is(err, fs.ErrNotExist) {
				return true
			}
		}
	}
	return false
}

func (c *Cache) Locate(ctx context.Context, infoHash string) (string, bool, error) {
	names, err := c.store.TorrentNames(ctx)
	if err != nil {
		return "", false, err
	}
	seen := map[string]bool{}
	for _, t := range names {
		if !strings.EqualFold(t.InfoHash, infoHash) || seen[t.Name] {
			continue
		}
		seen[t.Name] = true
		candidates := torrent.DiskNames(t.Name, t.InfoHash)
		if host, ok := torrent.StreamHost(t.Name); ok {
			candidates = append(candidates, host)
		}
		for _, n := range candidates {
			path := filepath.Join(c.dir, n)
			if _, err := os.Stat(path); err == nil {
				return path, true, nil
			}
		}
	}
	return "", false, nil
}

func (c *Cache) evict(ctx context.Context, e store.CacheEntry) error {
	if c.torrent != nil {
		live, err := c.torrent.Live(ctx)
		if err != nil {
			return err
		}
		if id, ok := live[strings.ToLower(e.InfoHash)]; ok {
			d, err := c.torrent.Details(ctx, id)
			if err != nil {
				return err
			}
			if !c.owns(d) {
				c.log.Warn("not deleting a download outside the cache folder", "hash", e.InfoHash, "folder", d.OutputFolder)
			} else if err := c.torrent.Delete(ctx, id); err != nil {
				if errors.Is(err, torrent.ErrUnavailable) {
					return err
				}
				c.log.Warn("delete torrent", "id", id, "err", err)
			}
		} else if err := c.removeByName(ctx, e, live); err != nil {
			c.log.Warn("delete download files", "hash", e.InfoHash, "err", err)
		}
	}
	c.unwatch(e.InfoHash)
	return c.store.DropTorrentCache(ctx, e.InfoHash)
}

func (c *Cache) removeByName(ctx context.Context, e store.CacheEntry, live map[string]int) error {
	name := e.Name
	if name == "" {
		if rows, err := c.store.CacheEntries(ctx); err == nil {
			for _, r := range rows {
				if strings.EqualFold(r.InfoHash, e.InfoHash) && r.Name != "" {
					name = r.Name
					break
				}
			}
		}
	}
	if name == "" {
		return nil
	}
	var refused error
	shared := c.namesOfOthers(ctx, e.InfoHash)
	tag := " [" + strings.ToLower(e.InfoHash)[:min(8, len(e.InfoHash))] + "]"
	for _, n := range torrent.DiskNames(name, e.InfoHash) {
		if !strings.Contains(strings.ToLower(n), tag) && shared[strings.ToLower(n)] {
			refused = fmt.Errorf("%q: %w", n, errNotOwnName)
			continue
		}
		found, err := c.removeNamed(ctx, n, live)
		if errors.Is(err, errNotOwnName) {
			refused = err
			continue
		}
		if found || err != nil {
			return err
		}
	}
	return refused
}

func (c *Cache) namesOfOthers(ctx context.Context, hash string) map[string]bool {
	out := map[string]bool{}
	names, err := c.store.TorrentNames(ctx)
	if err != nil {
		return out
	}
	for _, t := range names {
		if strings.EqualFold(t.InfoHash, hash) {
			continue
		}
		for _, n := range torrent.DiskNames(t.Name, t.InfoHash) {
			out[strings.ToLower(n)] = true
		}
	}
	return out
}

var errNotOwnName = errors.New("not a download's own name; nothing deleted")

func (c *Cache) removeNamed(ctx context.Context, name string, live map[string]int) (found bool, err error) {
	first := strings.ToLower(strings.Split(filepath.ToSlash(filepath.Clean(name)), "/")[0])
	if !filepath.IsLocal(name) || strings.ContainsAny(name, `/\`) || torrent.OwnFolder(first) {
		return false, fmt.Errorf("%q: %w", name, errNotOwnName)
	}
	path := filepath.Join(c.dir, name)
	if !torrent.Within(c.dir, path) || filepath.Clean(path) == filepath.Clean(c.dir) {
		return false, fmt.Errorf("%q is outside the cache: %w", name, errNotOwnName)
	}
	if _, err := os.Stat(path); err != nil {
		return false, nil
	}
	for _, id := range live {
		d, err := c.torrent.Details(ctx, id)
		if err != nil {
			continue
		}
		if samePath(d.OutputFolder, path) {
			return true, nil
		}
		for _, f := range d.Files {
			if samePath(filepath.Join(d.OutputFolder, onDisk(f)), path) {
				return true, nil
			}
		}
	}
	root, err := os.OpenRoot(c.dir)
	if err != nil {
		return true, err
	}
	defer root.Close()
	return true, root.RemoveAll(name)
}

func samePath(a, b string) bool {
	a, b = filepath.Clean(a), filepath.Clean(b)
	if runtime.GOOS == "linux" {
		return a == b
	}
	return strings.EqualFold(a, b)
}

func (c *Cache) refresh(ctx context.Context) error {
	if c.torrent == nil {
		return nil
	}
	if err := c.adopt(ctx); err != nil {
		c.log.Warn("adopt untracked torrents", "err", err)
	}
	if err := c.forgetVanished(ctx); err != nil {
		c.log.Warn("forget vanished downloads", "err", err)
	}

	entries, err := c.store.CacheEntries(ctx)
	if err != nil {
		return err
	}
	live, err := c.torrent.Live(ctx)
	if err != nil {
		return err
	}

	seenStats := map[int]torrent.Stats{}
	seenDetail := map[int]torrent.Detail{}

	for _, e := range entries {
		id, ok := live[strings.ToLower(e.InfoHash)]
		if !ok {
			continue
		}
		stats, known := seenStats[id]
		if !known {
			s, err := c.torrent.Stats(ctx, id)
			if err != nil {
				continue
			}
			stats, seenStats[id] = s, s
		}

		detail, known := seenDetail[id]
		if !known {
			d, err := c.torrent.Details(ctx, id)
			if err != nil {
				c.log.Warn("measure download", "id", id, "err", err)
				continue
			}
			detail, seenDetail[id] = d, d
		}

		bytes, done := heldBytes(detail, e.FileIndex), stats.FileDone(detail, e.FileIndex)
		if e.FileIndex == store.WholeTorrent {
			bytes, done = max(bytes, stats.ProgressBytes), stats.Finished
		}
		if stats.State == "live" {
			c.watch(e.InfoHash, stats.ProgressBytes, stats.Finished)
		} else {
			c.unwatch(e.InfoHash)
		}

		if err := c.store.SetCacheBytes(ctx, e.InfoHash, e.FileIndex, bytes, done); err != nil {
			return err
		}
	}
	return nil
}

func onDisk(f torrent.File) string {
	if len(f.Components) > 0 {
		return filepath.Join(f.Components...)
	}
	return filepath.FromSlash(f.Name)
}

func heldBytes(detail torrent.Detail, fileIndex int) int64 {
	var total int64
	for i, f := range detail.Files {
		if fileIndex == store.WholeTorrent && !f.Included {
			continue
		}
		if fileIndex != store.WholeTorrent && i != fileIndex {
			continue
		}

		path := filepath.Join(detail.OutputFolder, onDisk(f))
		info, err := os.Stat(path)
		if err != nil {
			continue
		}
		total += allocatedSize(path, info)
	}
	return total
}

func (c *Cache) adopt(ctx context.Context) error {
	live, err := c.torrent.List(ctx)
	if err != nil {
		return err
	}

	now := time.Now()
	c.mu.Lock()
	seen := make(map[string]time.Time, len(live.Torrents))
	for _, t := range live.Torrents {
		hash := strings.ToLower(t.InfoHash)
		if at, ok := c.seen[hash]; ok {
			seen[hash] = at
		} else {
			seen[hash] = now
		}
	}
	c.seen = seen
	c.mu.Unlock()

	known, err := c.store.CacheEntries(ctx)
	if err != nil {
		return err
	}
	tracked := make(map[string]struct{}, len(known))
	for _, e := range known {
		tracked[strings.ToLower(e.InfoHash)] = struct{}{}
	}

	var added int
	for _, t := range live.Torrents {
		hash := strings.ToLower(t.InfoHash)
		if hash == "" {
			continue
		}
		if _, ok := tracked[hash]; ok {
			continue
		}
		if now.Sub(seen[hash]) < adoptAfter {
			continue
		}
		if c.claimed != nil && c.claimed(hash) {
			continue
		}
		if d, err := c.torrent.Details(ctx, t.ID); err != nil || !c.owns(d) {
			continue
		}
		if err := c.store.TrackTorrent(ctx, hash, t.ID, t.Name); err != nil {
			c.log.Warn("track torrent", "hash", hash, "err", err)
			continue
		}
		added++
	}
	if added > 0 {
		c.log.Info("adopted untracked downloads", "count", added)
	}
	return nil
}

const EngineSessionDirName = torrent.EngineSessionDir

type Orphan struct {
	Name  string `json:"name"`
	Bytes int64  `json:"bytes"`
}

var orphanSettle = 3 * time.Second

func (c *Cache) Orphans(ctx context.Context, dryRun bool) ([]Orphan, error) {
	return c.orphans(ctx, dryRun, nil)
}

func (c *Cache) RemoveOrphans(ctx context.Context, names []string) ([]Orphan, error) {
	only := make(map[string]bool, len(names))
	for _, n := range names {
		only[n] = true
	}
	return c.orphans(ctx, false, only)
}

func foldName(s string) string { return strings.ToLower(norm.NFC.String(s)) }

func (c *Cache) orphans(ctx context.Context, dryRun bool, only map[string]bool) ([]Orphan, error) {
	list, err := c.torrent.List(ctx)
	if err != nil {
		return nil, err
	}
	known, err := c.store.TorrentNames(ctx)
	if err != nil {
		return nil, err
	}
	torrents := list.Torrents
	if !dryRun {
		select {
		case <-ctx.Done():
			return nil, ctx.Err()
		case <-time.After(orphanSettle):
		}
		again, err := c.torrent.List(ctx)
		if err != nil {
			return nil, err
		}
		torrents = append(torrents, again.Torrents...)
	}

	keep := map[string]bool{}
	for _, k := range known {
		keep[foldName(k.Name)] = true
		for _, name := range torrent.DiskNames(k.Name, k.InfoHash) {
			keep[foldName(name)] = true
		}
		if host, ok := torrent.StreamHost(k.Name); ok {
			keep[foldName(host)] = true
		}
	}
	for _, t := range torrents {
		keep[foldName(t.Name)] = true
		for _, name := range torrent.DiskNames(t.Name, t.InfoHash) {
			keep[foldName(name)] = true
		}
		d, err := c.torrent.Details(ctx, t.ID)
		if err != nil {
			return nil, err
		}
		if rel, err := filepath.Rel(c.dir, d.OutputFolder); err == nil && rel != "." && torrent.Within(c.dir, d.OutputFolder) {
			keep[foldName(strings.Split(filepath.ToSlash(rel), "/")[0])] = true
			continue
		}
		for _, f := range d.Files {
			if len(f.Components) > 0 {
				keep[foldName(f.Components[0])] = true
			}
			keep[foldName(f.Name)] = true
		}
	}

	entries, err := os.ReadDir(c.dir)
	if err != nil {
		return nil, err
	}

	root, err := os.OpenRoot(c.dir)
	if err != nil {
		return nil, err
	}
	defer root.Close()

	out := []Orphan{}
	for _, e := range entries {
		name := e.Name()
		if torrent.OwnFolder(name) || keep[foldName(name)] {
			continue
		}
		if only != nil && !only[name] {
			continue
		}
		path := filepath.Join(c.dir, name)
		if c.isProtected(path) {
			continue
		}
		o := Orphan{Name: name, Bytes: dirSize(path)}
		if !dryRun {
			if err := root.RemoveAll(name); err != nil {
				c.log.Warn("remove orphaned download", "path", name, "err", err)
				continue
			}
		}
		out = append(out, o)
	}

	if !dryRun && len(out) > 0 {
		c.log.Info("removed orphaned downloads", "files", len(out))
	}
	return out, nil
}

func dirSize(path string) int64 {
	info, err := os.Stat(path)
	if err != nil {
		return 0
	}
	if !info.IsDir() {
		return allocatedSize(path, info)
	}

	var total int64
	filepath.WalkDir(path, func(p string, d os.DirEntry, err error) error {
		if err != nil || d.IsDir() {
			return nil
		}
		if fi, err := d.Info(); err == nil {
			total += allocatedSize(p, fi)
		}
		return nil
	})
	return total
}
