package config

import (
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"slices"
	"strings"

	"github.com/BurntSushi/toml"
)

func Carry(from, to string) error {
	path := filepath.Join(from, "config.toml")
	raw, err := os.ReadFile(path)
	if err != nil && !errors.Is(err, fs.ErrNotExist) {
		return err
	}
	var was Config
	if _, err := toml.Decode(string(raw), &was); err != nil {
		return fmt.Errorf("%s: %w", path, err)
	}
	was.root = from
	folders := []string{
		fmt.Sprintf("cache_dir = %q", was.resolve(was.CacheDir, filepath.Join(from, "cache"))),
		fmt.Sprintf("bin_dir = %q", was.resolve(was.BinDir, filepath.Join(from, "bin"))),
	}
	if was.Data != "" {
		folders = append(folders, fmt.Sprintf("data_dir = %q", was.resolve(was.Data, "")))
	}
	if err := os.MkdirAll(to, 0o755); err != nil {
		return err
	}
	dest := filepath.Join(to, "config.toml")
	if _, err := os.Stat(dest); err == nil {
		if err := os.Rename(dest, dest+".before"); err != nil {
			return err
		}
	}
	return replaceFile(dest, []byte(strings.Join(append(folders, withoutFolders(string(raw))...), "\n")))
}

func withoutFolders(text string) []string {
	top := true
	return slices.DeleteFunc(strings.Split(text, "\n"), func(line string) bool {
		if strings.HasPrefix(strings.TrimSpace(line), "[") {
			top = false
		}
		key, _, set := strings.Cut(line, "=")
		return top && set && slices.Contains([]string{"cache_dir", "bin_dir", "data_dir"}, strings.TrimSpace(key))
	})
}
