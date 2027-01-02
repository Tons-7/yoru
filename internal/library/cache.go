package library

import (
	"cmp"
	"context"
	"crypto/rand"
	"errors"
	"fmt"
	"io/fs"
	"log/slog"
	"os"
	"path/filepath"
	"regexp"
	"runtime"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"

	"golang.org/x/text/unicode/norm"

	"yoru/internal/db"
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

	before     map[string]bool
	beforePath string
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

var errAway = errors.New("the episodes folder can't be reached")

func (c *Cache) Away() bool {
	_, err := os.Stat(c.dir)
	return err != nil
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
	if err := c.refresh(ctx); errors.Is(err, errAway) {
		c.log.Debug("no tidying while the episodes folder is away", "dir", c.dir)
		return SweepReport{}, nil
	} else if err != nil {
		c.log.Warn("refresh cache sizes", "err", err)
	}
	if c.newDatabase(ctx) {
		return SweepReport{}, nil
	}
	if eps, err := c.store.SupersededEpisodes(ctx); err == nil {
		for _, ep := range eps {
			dropSuperseded(ctx, c.store, c.torrent, c.log, ep.AnimeID, ep.EpKey, c.claimed)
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
	order, err := c.cleanable(ctx, usage.Entries)
	if err != nil {
		return SweepReport{}, err
	}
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

var thumbsFolder = regexp.MustCompile(`^(?:[0-9a-fA-F]{40}-\d+|[0-9a-f]{16})$`)

func (c *Cache) pruneThumbs(ctx context.Context) {
	dir := filepath.Join(c.dir, "thumbs")
	entries, err := os.ReadDir(dir)
	if err != nil {
		return
	}
	for _, e := range entries {
		info, err := e.Info()
		if err != nil || !e.IsDir() || !thumbsFolder.MatchString(e.Name()) {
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

func (c *Cache) evictDownTo(ctx context.Context, rep *SweepReport, target int64, order []store.CacheEntry, freed map[string]int64) (stuck int64) {
	gone := map[string]bool{}
	for _, e := range order {
		if rep.After-stuck <= target {
			break
		}
		if gone[e.InfoHash] || c.inUse(ctx, e.InfoHash) {
			continue
		}
		if err := c.evict(ctx, e); errors.Is(err, errUnrecorded) {
			c.log.Warn("stop making room; the database can't be written", "hash", e.InfoHash, "err", err)
			return stuck
		} else if errors.Is(err, ErrNotDeleted) {
			gone[e.InfoHash] = true
			stuck += freed[e.InfoHash]
			continue
		} else if err != nil {
			c.log.Warn("evict", "hash", e.InfoHash, "err", err)
			continue
		}
		gone[e.InfoHash] = true
		rep.Evicted++
		rep.Freed += freed[e.InfoHash]
		rep.After -= freed[e.InfoHash]
	}
	return stuck
}

func (c *Cache) MakeRoom(ctx context.Context, need int64, animeID int) bool {
	c.sweeping.Lock()
	defer c.sweeping.Unlock()

	usage, err := c.store.CacheUsage(ctx)
	if err != nil {
		return false
	}
	target := usage.Budget - need
	if usage.Budget <= 0 || usage.Bytes <= target || c.Away() {
		return true
	}
	if c.newDatabase(ctx) {
		return false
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
		for _, key := range e.Episodes() {
			if n, err := strconv.Atoi(key); err != nil || !watched[n] {
				spared[e.InfoHash] = true
			}
		}
	}
	freed := torrentBytes(usage.Entries)
	order, err := c.cleanable(ctx, usage.Entries)
	if err != nil {
		return false
	}
	order = slices.DeleteFunc(order, func(e store.CacheEntry) bool { return spared[e.InfoHash] })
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

func (c *Cache) cleanable(ctx context.Context, entries []store.CacheEntry) ([]store.CacheEntry, error) {
	waiting, err := c.store.StillToWatch(ctx)
	if err != nil {
		return nil, err
	}
	order := evictionOrder(entries, c.stalled(), c.lastPlayed(ctx))
	return slices.DeleteFunc(order, func(e store.CacheEntry) bool {
		return waiting[e.InfoHash] || c.fetching(e)
	}), nil
}

func (c *Cache) OverBudget(ctx context.Context, budget int64) (episodes int, bytes int64, err error) {
	usage, err := c.store.CacheUsage(ctx)
	if err != nil || budget <= 0 || usage.Bytes <= budget || keptBytes(usage.Entries) > budget {
		return 0, 0, err
	}
	order, err := c.cleanable(ctx, usage.Entries)
	if err != nil {
		return 0, 0, err
	}
	freed := torrentBytes(usage.Entries)
	gone := map[string]bool{}
	for _, e := range order {
		if !gone[e.InfoHash] {
			if usage.Bytes-bytes <= budget {
				continue
			}
			gone[e.InfoHash] = true
			bytes += freed[e.InfoHash]
		}
		episodes++
	}
	return episodes, bytes, nil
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
		inProgress := e.AnimeID != nil && *e.AnimeID == watching.animeID && slices.Contains(e.Episodes(), watching.epKey)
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
	if c.newDatabase(ctx) {
		return 0, nil
	}
	removed := 0
	if animeID != 0 {
		n, err := c.autoDeleteShow(ctx, animeID, nil)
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
		n, err := c.autoDeleteShow(ctx, other, entries)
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

func (c *Cache) autoDeleteShow(ctx context.Context, animeID int, seen []store.CacheEntry) (int, error) {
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
	if seen != nil {
		if going, _, err := c.goingWatched(ctx, animeID, mode, downloads, seen); err != nil || len(going) == 0 {
			return 0, err
		}
	}
	return c.removeWatched(ctx, animeID, mode, downloads)
}

func (c *Cache) removeWatched(ctx context.Context, animeID int, mode string, downloads bool) (int, error) {
	entries, err := c.store.CacheEntries(ctx)
	if err != nil {
		return 0, err
	}
	held := map[string]bool{}
	for _, e := range entries {
		if c.fetching(e) {
			held[e.InfoHash] = true
		}
	}
	going, staying, err := c.goingWatched(ctx, animeID, mode, downloads, entries)
	if err != nil || c.autoDeleteHeld(animeID) {
		return 0, err
	}

	removed := 0
	for hash, list := range going {
		files := map[int]bool{}
		for _, e := range list {
			if e.Complete || !held[hash] {
				files[e.FileIndex] = true
			}
		}
		if len(files) == 0 {
			continue
		}
		if !held[hash] && !staying[hash] && !c.inUse(ctx, hash) && !c.holdsUnrecorded(ctx, hash, files) {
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
		selected, arriving := map[int]bool{}, 0
		for _, f := range listed {
			selected[f.FileIndex] = true
			if f.FileIndex >= 0 && f.EpKey != "" && !files[f.FileIndex] {
				arriving++
			}
		}
		if held[hash] && arriving == 0 {
			continue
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
	finishedAt, partway, err := c.store.Viewings(ctx, animeID)
	if err != nil {
		return nil, nil, err
	}
	again := func(ep int, e store.CacheEntry) bool {
		at, ok := finishedAt[ep]
		return partway[ep] || (ok && at > 0 && e.Added > at) || (!ok && e.Rewatch)
	}
	done := func(ep int) bool {
		return watched[ep] && (mode == "now" || (watched[ep+1] && watched[ep+2]) || later[ep] >= 2)
	}
	going := map[string][]store.CacheEntry{}
	staying := map[string]bool{}
	for _, e := range entries {
		needed := func(key string) bool {
			ep, err := strconv.Atoi(key)
			return err != nil || !done(ep) || again(ep, e)
		}
		if e.AnimeID == nil || *e.AnimeID != animeID || e.Pinned || (e.Kept && !downloads) || slices.ContainsFunc(e.Episodes(), needed) {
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

func freshen(ctx context.Context, st *store.Store, tc *torrent.Client, id int, hash string) error {
	entries, err := st.CacheEntries(ctx)
	if err != nil {
		return err
	}
	detail, err := tc.Details(ctx, id)
	if err != nil {
		return err
	}
	stats, err := tc.Stats(ctx, id)
	if err != nil {
		return err
	}
	for _, e := range entries {
		if !strings.EqualFold(e.InfoHash, hash) {
			continue
		}
		bytes, done := measured(detail, stats, e.FileIndex)
		if bytes <= e.Bytes && (e.Complete || !done) {
			continue
		}
		if err := st.SetCacheBytes(ctx, e.InfoHash, e.FileIndex, max(bytes, e.Bytes), done || e.Complete); err != nil {
			return err
		}
	}
	return nil
}

func dropSuperseded(ctx context.Context, st *store.Store, tc *torrent.Client, log *slog.Logger, animeID int, epKey string, claimed func(hash string) bool) {
	hashes, err := st.Superseded(ctx, animeID, epKey)
	if err != nil {
		return
	}
	files, err := st.SupersededFiles(ctx, animeID, epKey)
	if err != nil {
		return
	}
	hashes = slices.DeleteFunc(hashes, func(hash string) bool {
		ready, err := st.SupersededReady(ctx, animeID, epKey, hash)
		return err != nil || !ready
	})
	files = slices.DeleteFunc(files, func(f store.FileRef) bool {
		ready, err := st.SupersededFileReady(ctx, animeID, epKey, f)
		return err != nil || !ready
	})
	if len(hashes)+len(files) == 0 {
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
	fresh := func(hash string) bool {
		id, ok := live[strings.ToLower(hash)]
		if !ok {
			return true
		}
		if err := freshen(ctx, st, tc, id, hash); err != nil {
			log.Warn("measure a superseded release", "hash", hash, "err", err)
			return false
		}
		return true
	}
	for _, hash := range hashes {
		if claimed != nil && claimed(strings.ToLower(hash)) || !fresh(hash) {
			continue
		}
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
		if !inEngine || !fresh(f.InfoHash) {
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
		return ErrGone
	}
	return nil
}

var (
	ErrGone    = errors.New("That download is already gone.")
	ErrPlaying = errors.New("That episode is playing right now.")

	ErrNotDeleted = errors.New("Yoru couldn't delete the files, so they still take up space. Check that Yoru may delete files on that drive, then try again.")
	ErrNotHeld    = errors.New("Yoru isn't downloading this any more.")
)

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
			return 0, ErrPlaying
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
			return 0, c.undeleted(infoHash, c.torrent.Delete(ctx, id))
		}
		return 0, ErrGone
	}

	if err := c.evict(ctx, store.CacheEntry{InfoHash: infoHash}); err != nil {
		return 0, err
	}
	return freed, nil
}

func (c *Cache) Clear(ctx context.Context, completedOnly bool) (removed int, freed int64, failed int, err error) {
	c.sweeping.Lock()
	defer c.sweeping.Unlock()
	if err := c.refresh(ctx); errors.Is(err, errAway) {
		return 0, 0, 0, errAway
	} else if err != nil {
		c.log.Debug("refresh cache sizes before clearing", "err", err)
	}
	entries, err := c.store.CacheEntries(ctx)
	if err != nil {
		return 0, 0, 0, err
	}

	held := map[string]bool{}
	for _, e := range entries {
		if e.Pinned || e.Kept || (completedOnly && !e.Complete) || c.fetching(e) {
			held[strings.ToLower(e.InfoHash)] = true
		}
	}

	tried := map[string]bool{}
	bytes := torrentBytes(entries)
	undeleted := 0

	for _, e := range entries {
		hash := strings.ToLower(e.InfoHash)
		if held[hash] || tried[hash] {
			continue
		}
		tried[hash] = true
		if c.inUse(ctx, hash) {
			continue
		}
		if err := c.evict(ctx, e); err != nil {
			c.log.Warn("clear download", "hash", hash, "err", err)
			failed++
			if errors.Is(err, ErrNotDeleted) {
				undeleted++
			}
			continue
		}
		removed++
		freed += bytes[e.InfoHash]
	}
	if removed == 0 && undeleted > 0 && undeleted == failed {
		return 0, 0, failed, ErrNotDeleted
	}
	return removed, freed, failed, nil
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
	Lead     *int    `json:"-"`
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
		return ErrNotHeld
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

func (c *Cache) WholeFile(ctx context.Context, infoHash string, fileIndex int) bool {
	if c.store.FileComplete(ctx, infoHash, fileIndex) {
		return true
	}
	if fileIndex < 0 {
		return c.Finished(ctx, infoHash)
	}
	have, ok := c.Loaded(ctx, infoHash, fileIndex)
	return ok && have.Length > 0 && len(have.Ranges) == 1 && have.Ranges[0] == torrent.ByteRange{To: have.Length}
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

func (c *Cache) EngineChanges() uint64 {
	if c == nil || c.torrent == nil {
		return 0
	}
	return c.torrent.Changes()
}

func (c *Cache) Progress(ctx context.Context) (map[string]Progress, error) {
	if c == nil || c.torrent == nil {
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
		p.Included, p.Lead = stats.FileIncluded, stats.Lead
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

	home := c.homeFolder(ctx)
	var dropped, spared int
	for hash, rows := range gone {
		if !c.missing(hash) || c.keptOnDisk(rows) {
			continue
		}
		if !home && slices.ContainsFunc(rows, func(e store.CacheEntry) bool { return e.Kept }) {
			spared++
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
	if spared > 0 {
		c.log.Debug("kept downloads belong to another episodes folder; they stay on record", "count", spared)
	}
	return nil
}

func (c *Cache) homeFolder(ctx context.Context) bool {
	path := filepath.Join(c.dir, EngineSessionDirName, "folder-id")
	raw, err := os.ReadFile(path)
	if err != nil && !errors.Is(err, fs.ErrNotExist) {
		return false
	}
	here := strings.TrimSpace(string(raw))
	recorded, err := c.store.Setting(ctx, db.FolderSetting)
	if err != nil {
		return false
	}
	if recorded != "" {
		return here == recorded
	}
	if here == "" {
		here = rand.Text()
		if os.MkdirAll(filepath.Dir(path), 0o755) != nil || os.WriteFile(path, []byte(here), 0o600) != nil {
			return true
		}
	}
	if err := c.store.SetSetting(ctx, db.FolderSetting, here); err != nil {
		c.log.Warn("remember the episodes folder", "err", err)
	}
	return true
}

func (c *Cache) keptOnDisk(rows []store.CacheEntry) bool {
	for _, e := range rows {
		if !e.Kept && !e.Complete || e.Name == "" {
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
	if c.Away() {
		return errAway
	}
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
			} else if err := c.undeleted(e.InfoHash, c.torrent.Delete(ctx, id)); err != nil {
				return err
			}
		} else if err := c.removeByName(ctx, e, live); errors.Is(err, errNotOwnName) {
			c.log.Warn("delete download files", "hash", e.InfoHash, "err", err)
		} else if err := c.undeleted(e.InfoHash, err); err != nil {
			return err
		}
	}
	c.unwatch(e.InfoHash)
	if err := c.store.DropTorrentCache(ctx, e.InfoHash); err != nil {
		return fmt.Errorf("%w: %w", errUnrecorded, err)
	}
	return nil
}

var errUnrecorded = errors.New("the removal could not be written down")

func (c *Cache) undeleted(hash string, err error) error {
	if err == nil || errors.Is(err, torrent.ErrUnavailable) || errors.Is(err, context.Canceled) {
		return err
	}
	c.log.Warn("delete download files", "hash", hash, "err", err)
	return ErrNotDeleted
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
		found, err := c.removeNamed(ctx, n, e.InfoHash, live)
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

func (c *Cache) removeNamed(ctx context.Context, name, hash string, live map[string]int) (found bool, err error) {
	first := strings.ToLower(strings.Split(filepath.ToSlash(filepath.Clean(name)), "/")[0])
	if !filepath.IsLocal(name) || strings.ContainsAny(name, `/\`) || torrent.OwnFolder(first) {
		return false, fmt.Errorf("%q: %w", name, errNotOwnName)
	}
	path := filepath.Join(c.dir, name)
	if !torrent.Within(c.dir, path) || filepath.Clean(path) == filepath.Clean(c.dir) {
		return false, fmt.Errorf("%q is outside the cache: %w", name, errNotOwnName)
	}
	info, err := os.Stat(path)
	if err != nil {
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
	if info.IsDir() {
		files, err := c.store.RecordedFiles(ctx, hash)
		if err != nil {
			return true, err
		}
		if len(files) > 0 {
			return true, c.removeRecorded(ctx, root, name, hash, files)
		}
	}
	return true, root.RemoveAll(name)
}

func (c *Cache) removeRecorded(ctx context.Context, root *os.Root, folder, hash string, files []int) error {
	var failed error
	for _, index := range files {
		if _, err := c.removeRecordedFile(ctx, hash, index); err != nil {
			failed = err
		}
	}
	var folders []string
	fs.WalkDir(root.FS(), folder, func(path string, d fs.DirEntry, err error) error {
		if err == nil && d.IsDir() {
			folders = append(folders, path)
		}
		return nil
	})
	for _, f := range slices.Backward(folders) {
		root.Remove(filepath.FromSlash(f))
	}
	return failed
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
	if c.Away() {
		return errAway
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

		bytes, done := measured(detail, stats, e.FileIndex)
		if stats.State == "live" {
			c.watch(e.InfoHash, stats.ProgressBytes, stats.Finished)
		} else {
			c.unwatch(e.InfoHash)
		}

		if bytes == e.Bytes && done == e.Complete {
			continue
		}
		if err := c.store.SetCacheBytes(ctx, e.InfoHash, e.FileIndex, bytes, done); err != nil {
			return err
		}
	}
	return c.store.DropArrivedFailures(ctx)
}

func onDisk(f torrent.File) string {
	if len(f.Components) > 0 {
		return filepath.Join(f.Components...)
	}
	return filepath.FromSlash(f.Name)
}

func measured(detail torrent.Detail, stats torrent.Stats, fileIndex int) (bytes int64, done bool) {
	bytes = heldBytes(detail, fileIndex)
	if fileIndex == store.WholeTorrent {
		return max(bytes, stats.ProgressBytes), stats.Finished
	}
	return bytes, stats.FileDone(detail, fileIndex)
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

func (c *Cache) newDatabase(ctx context.Context) bool {
	v, err := c.store.Setting(ctx, db.PreviousSetting)
	return err != nil || v != ""
}

func (c *Cache) heldBefore(ctx context.Context) map[string]bool {
	path, err := c.store.Setting(ctx, db.PreviousSetting)
	if err != nil || path == "" || path == "none" {
		return nil
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.beforePath != path {
		held, err := db.DownloadsIn(path)
		if err != nil {
			c.log.Warn("read which downloads the earlier database kept", "path", path, "err", err)
		}
		c.before, c.beforePath = held, path
	}
	return c.before
}

func (c *Cache) CarryKept(ctx context.Context) {
	held := c.heldBefore(ctx)
	if len(held) == 0 {
		return
	}
	entries, err := c.store.CacheEntries(ctx)
	if err != nil {
		c.log.Warn("carry over the kept downloads", "err", err)
		return
	}
	for _, e := range entries {
		if e.Kept || !held[strings.ToLower(e.InfoHash)] {
			continue
		}
		if _, err := c.store.KeepDownload(ctx, e.InfoHash, true); err != nil {
			c.log.Warn("carry over a kept download", "hash", e.InfoHash, "err", err)
		}
	}
}

func (c *Cache) adopt(ctx context.Context) error {
	live, err := c.torrent.List(ctx)
	if err != nil {
		return err
	}
	arriving := c.newDatabase(ctx)
	settled := arriving && len(live.Torrents) > 0
	var before map[string]bool
	if arriving {
		c.CarryKept(ctx)
		before = c.heldBefore(ctx)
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
			settled = false
			continue
		}
		if c.claimed != nil && c.claimed(hash) {
			continue
		}
		d, err := c.torrent.Details(ctx, t.ID)
		if err != nil {
			settled = false
			continue
		}
		if !c.owns(d) {
			continue
		}
		if err := c.store.TrackTorrent(ctx, hash, t.ID, t.Name); err != nil {
			c.log.Warn("track torrent", "hash", hash, "err", err)
			settled = false
			continue
		}
		added++
		if !arriving {
			continue
		}
		if kept, known := before[hash]; kept || !known {
			if _, err := c.store.KeepDownload(ctx, hash, true); err != nil {
				c.log.Warn("keep a download from before", "hash", hash, "err", err)
				settled = false
			}
		}
	}
	if settled {
		if err := c.store.SetSetting(ctx, db.PreviousSetting, ""); err != nil {
			return err
		}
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

	theirs, err := c.theirs(ctx)
	if err != nil {
		return nil, err
	}
	out := []Orphan{}
	for _, e := range entries {
		name := e.Name()
		if torrent.OwnFolder(name) || keep[foldName(name)] || theirs(name) {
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
