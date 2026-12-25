package library

import (
	"context"
	"encoding/json"
	"os"
	"path/filepath"
	"slices"

	"yoru/internal/torrent"
)

const foreignSetting = "cache.foreign"

func ForeignFiles(dir string) []string {
	entries, err := os.ReadDir(dir)
	if err != nil {
		return nil
	}
	var names []string
	for _, e := range entries {
		switch e.Name() {
		case torrent.CacheLockName, torrent.EngineSessionDir, torrent.LegacySessionDir:
			return nil
		}
		if !torrent.OwnFolder(e.Name()) {
			names = append(names, e.Name())
		}
	}
	return names
}

func (c *Cache) LeaveAlone(ctx context.Context, names []string) {
	if len(names) == 0 {
		return
	}
	folders, err := c.foreign(ctx)
	if err == nil {
		dir := foldName(filepath.Clean(c.dir))
		for _, name := range names {
			if !slices.Contains(folders[dir], name) {
				folders[dir] = append(folders[dir], name)
			}
		}
		var raw []byte
		if raw, err = json.Marshal(folders); err == nil {
			err = c.store.SetSetting(ctx, foreignSetting, string(raw))
		}
	}
	if err != nil {
		c.log.Warn("remember the files already in the episodes folder", "err", err)
	}
}

func (c *Cache) foreign(ctx context.Context) (map[string][]string, error) {
	folders := map[string][]string{}
	raw, err := c.store.Setting(ctx, foreignSetting)
	if err != nil || raw == "" {
		return folders, err
	}
	return folders, json.Unmarshal([]byte(raw), &folders)
}

func (c *Cache) theirs(ctx context.Context) (func(path string) bool, error) {
	folders, err := c.foreign(ctx)
	if err != nil {
		return nil, err
	}
	roots, err := libraryRoots(ctx, c.store)
	if err != nil {
		return nil, err
	}
	for _, root := range slices.Clone(roots) {
		if real, err := filepath.EvalSymlinks(root); err == nil && real != root {
			roots = append(roots, real)
		}
	}
	names := map[string]bool{}
	for _, name := range folders[foldName(filepath.Clean(c.dir))] {
		names[foldName(name)] = true
	}
	folder := []string{c.dir}
	if real, err := filepath.EvalSymlinks(c.dir); err == nil && real != c.dir {
		folder = append(folder, real)
	}
	return func(name string) bool {
		return names[foldName(name)] || slices.ContainsFunc(roots, func(root string) bool {
			return slices.ContainsFunc(folder, func(dir string) bool {
				return torrent.Within(root, dir) && torrent.Within(dir, root) || torrent.Within(filepath.Join(dir, name), root)
			})
		})
	}, nil
}
