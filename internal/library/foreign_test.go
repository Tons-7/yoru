package library

import (
	"context"
	"encoding/json"
	"os"
	"path/filepath"
	"slices"
	"testing"

	"yoru/internal/torrent"
)

func strays(t *testing.T, c *Cache, names ...string) {
	t.Helper()
	for _, name := range names {
		if err := os.MkdirAll(filepath.Join(c.dir, name), 0o755); err != nil {
			t.Fatal(err)
		}
	}
}

func orphanNames(t *testing.T, c *Cache) []string {
	t.Helper()
	found, err := c.Orphans(context.Background(), true)
	if err != nil {
		t.Fatal(err)
	}
	var names []string
	for _, o := range found {
		names = append(names, o.Name)
	}
	return names
}

func TestFilesAlreadyInTheEpisodesFolderAreNeverOfferedForDeletion(t *testing.T) {
	c, _, _ := ownedFixture(t)
	strays(t, c, "My videos", "hls")
	theirs := ForeignFiles(c.dir)
	if !slices.Equal(theirs, []string{"My videos"}) {
		t.Fatalf("already there = %v, want My videos", theirs)
	}
	c.LeaveAlone(t.Context(), theirs)

	strays(t, c, torrent.EngineSessionDir, "left over")
	if again := ForeignFiles(c.dir); again != nil {
		t.Errorf("a folder Yoru already uses named %v", again)
	}
	if names := orphanNames(t, c); !slices.Equal(names, []string{"left over"}) {
		t.Errorf("offered for deletion: %v, want only what Yoru left", names)
	}
}

func TestLinkedFoldersInTheEpisodesFolderAreNeverOfferedForDeletion(t *testing.T) {
	c, st, _ := ownedFixture(t)
	strays(t, c, "Mine/Season 1", "left over")
	link := func(dir string) {
		t.Helper()
		raw, _ := json.Marshal([]string{dir})
		if err := st.SetSetting(t.Context(), "library.paths", string(raw)); err != nil {
			t.Fatal(err)
		}
	}
	for _, linked := range []string{"Mine", "Mine/Season 1"} {
		link(filepath.Join(c.dir, linked))
		if names := orphanNames(t, c); !slices.Equal(names, []string{"left over"}) {
			t.Errorf("%s linked: offered %v, want only left over", linked, names)
		}
	}
	link(c.dir)
	if names := orphanNames(t, c); len(names) != 0 {
		t.Errorf("the whole folder is linked, yet %v is offered", names)
	}
	link(filepath.Dir(c.dir))
	if names := orphanNames(t, c); !slices.Contains(names, "left over") {
		t.Errorf("a linked folder around the episodes folder hides leftovers: %v", names)
	}
}
