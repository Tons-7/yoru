package library

import (
	"context"
	"testing"

	"yoru/internal/store"
)

func rewatchFixture(t *testing.T) (*Cache, *store.Store) {
	t.Helper()
	c, st := newCache(t)
	ctx := context.Background()
	for key, value := range map[string]string{"cache.autodelete": "now", "cache.autodelete_downloads": "true"} {
		if err := st.SetSetting(ctx, key, value); err != nil {
			t.Fatal(err)
		}
	}
	return c, st
}

func listProgress(t *testing.T, st *store.Store, progress int) {
	t.Helper()
	status := "CURRENT"
	if _, err := st.ImportList(context.Background(),
		[]store.Anime{{ID: 235, Romaji: "Meitantei Conan", Synonyms: "[]", Genres: "[]"}},
		[]store.Entry{{ID: 1, AnimeID: 235, Status: &status, Progress: progress, UpdatedAt: 1000 + progress}}, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
}

func TestADownloadOfAnEpisodeTheListHadWatchedStaysUntilItIsWatchedAgain(t *testing.T) {
	c, st := rewatchFixture(t)
	ctx := context.Background()
	listProgress(t, st, 1225)
	episode(t, st, "again", 1, 235, 174)
	if _, err := st.KeepDownload(ctx, "again", true); err != nil {
		t.Fatal(err)
	}

	if n, err := c.AutoDelete(ctx, 235); err != nil || n != 0 {
		t.Fatalf("removed %d (err %v) of an episode just downloaded to rewatch", n, err)
	}
	listProgress(t, st, 1226)
	if n, _ := c.AutoDelete(ctx, 235); n != 0 {
		t.Fatalf("removed %d once a newer episode was watched", n)
	}

	if _, err := st.MarkWatched(ctx, 235, 174); err != nil {
		t.Fatal(err)
	}
	if n, _ := c.AutoDelete(ctx, 235); n != 1 {
		t.Fatalf("removed %d after the rewatch, want the episode gone", n)
	}
}

func TestADownloadWatchedElsewhereAfterwardsStillGoes(t *testing.T) {
	c, st := rewatchFixture(t)
	ctx := context.Background()
	listProgress(t, st, 173)
	episode(t, st, "new", 1, 235, 174)

	if n, _ := c.AutoDelete(ctx, 235); n != 0 {
		t.Fatalf("removed %d before it was watched", n)
	}
	listProgress(t, st, 174)
	if n, _ := c.AutoDelete(ctx, 235); n != 1 {
		t.Fatalf("removed %d once the list counted it watched, want 1", n)
	}
}

func setList(t *testing.T, st *store.Store, status string, progress, at int) {
	t.Helper()
	if _, err := st.ImportList(context.Background(),
		[]store.Anime{{ID: 235, Romaji: "Meitantei Conan", Synonyms: "[]", Genres: "[]"}},
		[]store.Entry{{ID: 1, AnimeID: 235, Status: &status, Progress: progress, UpdatedAt: at}}, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
}

func removes(t *testing.T, c *Cache, want int, when string) {
	t.Helper()
	if n, err := c.AutoDelete(context.Background(), 235); err != nil || n != want {
		t.Fatalf("%s: removed %d (%v), want %d", when, n, err, want)
	}
}

func TestUndoingAMarkKeepsTheDownloadToRewatch(t *testing.T) {
	c, st := rewatchFixture(t)
	ctx := context.Background()
	listProgress(t, st, 1225)
	episode(t, st, "again", 1, 235, 174)
	before, err := st.BeforeMark(ctx, 235, 174)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := st.MarkWatched(ctx, 235, 174); err != nil {
		t.Fatal(err)
	}
	if err := st.UndoMark(ctx, 235, 174, before); err != nil {
		t.Fatal(err)
	}
	removes(t, c, 0, "after the undo")
	if _, err := st.MarkWatched(ctx, 235, 174); err != nil {
		t.Fatal(err)
	}
	removes(t, c, 1, "after the rewatch")
}

func TestAFileOfTwoEpisodesFollowsTheOneItWasDownloadedFor(t *testing.T) {
	c, st := rewatchFixture(t)
	listProgress(t, st, 167)
	episode(t, st, "pair", 1, 235, 168)
	episode(t, st, "pair", 1, 235, 167)
	removes(t, c, 0, "downloaded for 168, then to rewatch 167")

	c, st = rewatchFixture(t)
	listProgress(t, st, 167)
	episode(t, st, "pair", 1, 235, 167)
	episode(t, st, "pair", 1, 235, 168)
	removes(t, c, 0, "before 168 was watched")
	listProgress(t, st, 168)
	removes(t, c, 1, "once 168 was watched elsewhere")
}

func TestARewatchStartedOverIsTidiedAsItIsWatched(t *testing.T) {
	for name, start := range map[string]func(*store.Store) error{
		"on AniList": func(st *store.Store) error { setList(t, st, "REPEATING", 0, 2000); return nil },
		"in Yoru":    func(st *store.Store) error { return st.SetListStatus(context.Background(), 235, "REPEATING", -1) },
		"on MyAnimeList": func(st *store.Store) error {
			_, err := st.ApplyRemote(context.Background(), store.RemoteEntry{AnimeID: 235, Status: "REPEATING", Since: 1 << 40})
			return err
		},
		"from a file": func(st *store.Store) error {
			_, err := st.ImportEntries(context.Background(), []store.ExportEntry{{AnimeID: 235, Status: "REPEATING", Repeat: 1}})
			return err
		},
		"unwatched": func(st *store.Store) error { return st.Unwatch(context.Background(), 235, 1) },
		"removed":   func(st *store.Store) error { return st.RemoveListEntry(context.Background(), 235) },
	} {
		t.Run(name, func(t *testing.T) {
			c, st := rewatchFixture(t)
			setList(t, st, "COMPLETED", 12, 1000)
			episode(t, st, "again", 1, 235, 3)
			if err := start(st); err != nil {
				t.Fatal(err)
			}
			removes(t, c, 0, "before it was watched again")
			if _, err := st.ApplyRemote(context.Background(), store.RemoteEntry{AnimeID: 235, Status: "REPEATING", Progress: 2, Since: 1 << 40}); err != nil {
				t.Fatal(err)
			}
			removes(t, c, 0, "while the rewatch is at episode 2")
			if _, err := st.ApplyRemote(context.Background(), store.RemoteEntry{AnimeID: 235, Status: "REPEATING", Progress: 5, Since: 1 << 40}); err != nil {
				t.Fatal(err)
			}
			removes(t, c, 1, "once the rewatch passed it elsewhere")
		})
	}
}

func TestARewatchFoundPartWayInASyncCountsWhatItWatched(t *testing.T) {
	c, st := rewatchFixture(t)
	setList(t, st, "COMPLETED", 12, 1000)
	episode(t, st, "again", 1, 235, 3)
	episode(t, st, "later", 2, 235, 8)
	setList(t, st, "REPEATING", 5, 2000)
	removes(t, c, 1, "with the rewatch at episode 5")
	if !hashes(t, st)["later"] {
		t.Fatal("the episode still ahead was removed")
	}

	episode(t, st, "once more", 3, 235, 2)
	setList(t, st, "REPEATING", 4, 3000)
	removes(t, c, 0, "with episode 2 downloaded to see once more")
}
