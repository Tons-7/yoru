package library

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func TestOnlyOurOwnPreviewFoldersArePruned(t *testing.T) {
	c, _ := newCache(t)
	old := time.Now().Add(-90 * 24 * time.Hour)
	ours := []string{strings.Repeat("a", 40) + "-0", "0123456789abcdef"}
	theirs := []string{"Holiday 2024", "covers", "0123456789ABCDEF-x"}
	for _, name := range append(ours, theirs...) {
		dir := filepath.Join(c.dir, "thumbs", name)
		if err := os.MkdirAll(dir, 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.Chtimes(dir, old, old); err != nil {
			t.Fatal(err)
		}
	}
	c.pruneThumbs(t.Context())
	there := func(name string) bool {
		_, err := os.Stat(filepath.Join(c.dir, "thumbs", name))
		return err == nil
	}
	for _, name := range ours {
		if there(name) {
			t.Errorf("old previews stay: %s", name)
		}
	}
	for _, name := range theirs {
		if !there(name) {
			t.Errorf("a folder Yoru never made was deleted: %s", name)
		}
	}
}
