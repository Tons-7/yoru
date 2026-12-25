package library

import (
	"context"
	"fmt"
	"os"
	"path/filepath"
	"strings"

	"yoru/internal/torrent"
)

func (c *Cache) PauseFile(ctx context.Context, infoHash string, index int, paused bool) error {
	if c.torrent == nil {
		return fmt.Errorf("torrent engine unavailable")
	}
	id, ok, err := c.findLive(ctx, infoHash)
	if err != nil {
		return err
	}
	if !ok {
		return ErrNotHeld
	}
	return c.torrent.IncludeFile(ctx, id, index, !paused)
}

func (c *Cache) FilePlaying(ctx context.Context, infoHash string, index int) bool {
	entries, err := c.store.CacheEntries(ctx)
	if err != nil {
		return false
	}
	for _, e := range entries {
		if strings.EqualFold(e.InfoHash, infoHash) && e.FileIndex == index && e.Pinned {
			return true
		}
	}
	return false
}

func (c *Cache) RemoveFile(ctx context.Context, infoHash string, index int) (int64, error) {
	files, err := c.store.DownloadFiles(ctx, infoHash)
	if err != nil {
		return 0, err
	}
	found, others := false, 0
	for _, f := range files {
		switch {
		case f.FileIndex == index:
			found = true
		case f.FileIndex >= 0 && f.EpKey != "":
			others++
		}
	}
	if !found {
		return 0, ErrGone
	}
	if others == 0 && !c.holdsUnrecorded(ctx, infoHash, map[int]bool{index: true}) {
		return c.Remove(ctx, infoHash)
	}
	if c.Away() {
		return 0, errAway
	}

	entries, err := c.store.CacheEntries(ctx)
	if err != nil {
		return 0, err
	}
	var freed int64
	for _, e := range entries {
		if !strings.EqualFold(e.InfoHash, infoHash) || e.FileIndex != index {
			continue
		}
		if e.Pinned {
			return 0, ErrPlaying
		}
		freed = e.Bytes
	}
	id, ok, err := c.findLive(ctx, infoHash)
	if err != nil {
		return 0, err
	}
	if ok {
		if err := c.undeleted(infoHash, c.torrent.DeleteFile(ctx, id, index)); err != nil {
			return 0, err
		}
	} else if gone, err := c.removeRecordedFile(ctx, infoHash, index); err != nil {
		return 0, c.undeleted(infoHash, err)
	} else if !gone {
		freed = 0
	}
	if err := c.store.DropTorrentFile(ctx, infoHash, index); err != nil {
		return 0, err
	}
	c.log.Info("one episode of a pack removed", "hash", infoHash, "file", index)
	return freed, nil
}

func (c *Cache) removeRecordedFile(ctx context.Context, infoHash string, index int) (found bool, err error) {
	name, recorded, err := c.store.TorrentFilePath(ctx, infoHash, index)
	if err != nil || name == "" || recorded == "" || strings.ContainsAny(name, `/\`) || torrent.OwnFolder(name) {
		return false, nil
	}
	parts := strings.FieldsFunc(recorded, func(r rune) bool { return r == '/' || r == '\\' })
	if len(parts) > 1 && strings.EqualFold(parts[0], name) {
		parts = parts[1:]
	}
	if len(parts) == 0 {
		return false, nil
	}
	for i, part := range parts {
		parts[i] = torrent.SafeName(part)
	}
	shared := c.namesOfOthers(ctx, infoHash)
	tag := " [" + strings.ToLower(infoHash)[:min(8, len(infoHash))] + "]"
	var tops []string
	for _, n := range torrent.DiskNames(name, infoHash) {
		if low := strings.ToLower(n); strings.Contains(low, tag) || !shared[low] {
			tops = append(tops, n)
		}
	}
	root, err := os.OpenRoot(c.dir)
	if err != nil {
		return false, nil
	}
	defer root.Close()
	for _, top := range tops {
		rel := filepath.Join(append([]string{top}, parts...)...)
		if !filepath.IsLocal(rel) || !torrent.Within(c.dir, filepath.Join(c.dir, rel)) {
			continue
		}
		info, err := root.Stat(rel)
		if err != nil || info.IsDir() {
			continue
		}
		return true, root.Remove(rel)
	}
	return false, nil
}
