package library

import (
	"context"
	"fmt"
	"path/filepath"
	"strings"
	"testing"

	"yoru/internal/store"
)

func TestSweepSparesAnEpisodeNobodyWatchedYet(t *testing.T) {
	c, st := newCache(t)
	ctx := context.Background()
	if _, err := st.ImportList(ctx, []store.Anime{
		{ID: 7, Romaji: "Watching", Synonyms: "[]", Genres: "[]"},
		{ID: 8, Romaji: "Finished", Synonyms: "[]", Genres: "[]"},
		{ID: 9, Romaji: "Other", Synonyms: "[]", Genres: "[]"},
	}, []store.Entry{
		{ID: 1, AnimeID: 7, Status: new("CURRENT"), Progress: 2},
		{ID: 2, AnimeID: 8, Status: new("COMPLETED"), Progress: 12},
	}, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	episode(t, st, "seen", 1, 7, 2)
	episode(t, st, "ahead", 2, 7, 3)
	episode(t, st, "finished", 3, 8, 5)
	episode(t, st, "never", 4, 9, 1)
	cache(t, st, "unknown", 5, 1<<30, false)
	st.SetSetting(ctx, "cache.budget_bytes", fmt.Sprint(1<<30))

	if n, bytes, err := c.OverBudget(ctx, 1<<30); err != nil || n != 3 || bytes != 3<<30 {
		t.Errorf("asking first says %d episodes and %d bytes (%v), want 3 and 3 GB", n, bytes, err)
	}
	if left := hashes(t, st); len(left) != 5 {
		t.Fatalf("asking removed something: %v", left)
	}
	rep, err := c.Sweep(ctx)
	if err != nil || rep.Evicted != 3 {
		t.Fatalf("report %+v (%v), want 3 gone", rep, err)
	}
	if left := hashes(t, st); len(left) != 2 || !left["ahead"] || !left["never"] {
		t.Errorf("left = %v, want the two nobody watched", left)
	}
}

func TestASmallerLimitCountsOnlyWhatWouldGo(t *testing.T) {
	c, st := newCache(t)
	ctx := context.Background()
	for ep := 1; ep <= 4; ep++ {
		episode(t, st, "pack", ep, 7, ep)
		if _, err := st.MarkWatched(ctx, 7, ep); err != nil {
			t.Fatal(err)
		}
	}
	cache(t, st, "playing", 9, 1<<30, true)
	for budget, want := range map[int64]int{10 << 30: 0, 5 << 30: 0, 4 << 30: 4, 1 << 30: 4, 0: 0} {
		if n, bytes, err := c.OverBudget(ctx, budget); err != nil || n != want || bytes != int64(want)<<30 {
			t.Errorf("a limit of %d GB: %d episodes, %d bytes (%v), want %d", budget>>30, n, bytes, err, want)
		}
	}
	if _, err := st.KeepFile(ctx, "pack", 1, true); err != nil {
		t.Fatal(err)
	}
	if n, _, _ := c.OverBudget(ctx, 1<<30); n != 0 {
		t.Errorf("a kept pack counts as %d episodes to go", n)
	}
}

func TestAFullDriveIsNamedWhenAnEpisodeCannotLoad(t *testing.T) {
	was := freeSpace
	t.Cleanup(func() { freeSpace = was })
	dir := t.TempDir()
	disk := fmt.Errorf("%w: There is not enough space on the disk.", errDisk)
	for free, want := range map[int64]string{
		20 << 20: "drive " + filepath.VolumeName(dir) + " on the PC is full, so episode 5 can't be loaded",
		50 << 30: "the download drive can't be written to",
	} {
		if filepath.VolumeName(dir) == "" {
			want = strings.Replace(want, "drive  on the PC", "the drive with the episodes", 1)
		}
		freeSpace = func(string) (int64, string, error) { return free, "", nil }
		if err := namingDrive(notDelivered(5, false, []error{disk}, 0), dir, 5); !strings.Contains(err.Error(), want) {
			t.Errorf("%d MB free: %q, want %q in it", free>>20, err, want)
		}
	}
	freeSpace = func(string) (int64, string, error) { return 0, "", nil }
	if err := namingDrive(notDelivered(5, false, []error{errStalled}, 0), dir, 5); strings.Contains(err.Error(), "full") {
		t.Errorf("slow peers are blamed on the drive: %q", err)
	}
}
