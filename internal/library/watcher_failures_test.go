package library

import (
	"context"
	"database/sql"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"yoru/internal/db"
	"yoru/internal/store"
)

func storeWithDB(t *testing.T) (*store.Store, *sql.DB) {
	t.Helper()
	conn, err := db.Open(filepath.Join(t.TempDir(), "test.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { conn.Close() })
	if err := conn.Migrate(); err != nil {
		t.Fatal(err)
	}
	return store.New(conn), conn.W
}

func runSQL(t *testing.T, w *sql.DB, query string) {
	t.Helper()
	if _, err := w.Exec(query); err != nil {
		t.Fatal(err)
	}
}

func TestAPollWhoseEverySearchFailedSaysSo(t *testing.T) {
	st := prefetchStore(t)
	setAiring(t, st, 5, time.Now().Add(time.Hour))
	w := NewWatcher(st, NewFinder(st, brokenIndexer{}, discard()), discard())
	if _, err := w.Poll(t.Context()); err == nil || !strings.HasPrefix(err.Error(), "couldn't search for releases") {
		t.Fatalf("err = %v, want the failed search", err)
	}

	w = NewWatcher(st, NewFinder(st, nil, discard()), discard())
	if _, err := w.Poll(t.Context()); err != nil {
		t.Fatalf("err = %v without any release site, want none", err)
	}
	w = watcherWith(st)
	if _, err := w.Poll(t.Context()); err != nil {
		t.Fatalf("err = %v though the sites answered", err)
	}
}

func TestAnEpisodeThatCouldNotJoinTheQueueIsTriedAgain(t *testing.T) {
	st, conn := storeWithDB(t)
	setAiring(t, st, 5, time.Now().Add(time.Hour))
	w := autoWatcher(t, st, fixedIndexer{results: releasesOf(4, 4)})
	runSQL(t, conn, `CREATE TRIGGER locked BEFORE INSERT ON download_queue BEGIN SELECT RAISE(FAIL, 'database is locked'); END`)
	if rep, _ := w.Poll(t.Context()); rep.Downloaded != 0 || rep.Notified != 0 {
		t.Fatalf("report = %+v while nothing could be queued", rep)
	}
	runSQL(t, conn, `DROP TRIGGER locked`)
	if rep, _ := w.Poll(t.Context()); rep.Downloaded != 1 || rep.Notified != 1 {
		t.Fatalf("report = %+v, want episode 4 queued and announced on the next check", rep)
	}
}

func TestAnAlertThatCannotBeNotedIsNotSaved(t *testing.T) {
	st, conn := storeWithDB(t)
	setAiring(t, st, 5, time.Now().Add(time.Hour))
	w := watcherWith(st, releasesOf(4, 4)...)
	runSQL(t, conn, `CREATE TRIGGER locked BEFORE INSERT ON notified_release BEGIN SELECT RAISE(FAIL, 'database is locked'); END`)
	w.Poll(t.Context())
	if got := notifications(t, st); len(got) != 0 {
		t.Fatalf("notifications = %+v, want none that would come again", got)
	}
	runSQL(t, conn, `DROP TRIGGER locked`)
	w.Poll(t.Context())
	w.Poll(t.Context())
	if got := notifications(t, st); len(got) != 1 {
		t.Fatalf("%d notifications, want one", len(got))
	}
}

func TestAHeldEpisodeKeepsItsWaitWhenTheQueueFails(t *testing.T) {
	st, conn := storeWithDB(t)
	ctx := t.Context()
	setAiring(t, st, 5, time.Now().Add(time.Hour))
	w := autoWatcher(t, st, fixedIndexer{results: releasesOf(4, 4)})
	runSQL(t, conn, `INSERT INTO release_wait (anime_id, episode, first_seen) VALUES (1, 4, 1)`)
	st.SetAnimePref(ctx, 1, "autodownload.wait_hours", "1")
	runSQL(t, conn, `CREATE TRIGGER locked BEFORE INSERT ON download_queue BEGIN SELECT RAISE(FAIL, 'database is locked'); END`)
	w.Poll(ctx)
	if waits, _ := st.Waits(ctx, 1); len(waits) != 1 {
		t.Fatalf("waits = %+v, want episode 4 still waiting", waits)
	}
	runSQL(t, conn, `DROP TRIGGER locked`)
	w.Poll(ctx)
	if got := episodesQueued(t, st); len(got) != 1 || got[0] != 4 {
		t.Fatalf("queued %v, want episode 4", got)
	}
}

func TestAnAskedEpisodeWatchedElsewhereIsNotDownloaded(t *testing.T) {
	st := prefetchStore(t)
	ctx := t.Context()
	setAiring(t, st, 5, time.Now().Add(time.Hour))
	w := autoWatcher(t, st, fixedIndexer{results: releasesOf(3, 3)})
	st.SetAnimePref(ctx, 1, "autodownload.want", "3")
	w.Poll(ctx)
	if got := episodesQueued(t, st); len(got) != 0 {
		t.Fatalf("queued %v though episode 3 was watched", got)
	}
	if got := notifications(t, st); len(got) != 0 {
		t.Fatalf("notifications = %+v, want none", got)
	}
	if n := w.asked(ctx, 1); n != 0 {
		t.Fatalf("still asks for episode %d", n)
	}
}

func TestADubTakenByItselfIsStillAnnounced(t *testing.T) {
	st := prefetchStore(t)
	ctx := t.Context()
	setAiring(t, st, 5, time.Now().Add(time.Hour))
	st.SetSetting(ctx, "notify.releases", "dub")
	const dub = "2222222222222222222222222222222222222222"
	if err := st.RecordFetched(ctx, dub, 1, 4); err != nil {
		t.Fatal(err)
	}
	w := watcherWith(st, release(dub, "[Best] Show - 04 [1080p][Dual Audio].mkv", 500))
	w.Poll(ctx)
	if got := notifications(t, st); len(got) != 1 || episodeOf(got[0]) != 4 {
		t.Fatalf("notifications = %+v, want the dub of episode 4", got)
	}
	w.Poll(ctx)
	if got := notifications(t, st); len(got) != 1 {
		t.Fatalf("announced %d times", len(got))
	}
}

func TestAPreviewLeavesTheCheckedTimeAlone(t *testing.T) {
	st := prefetchStore(t)
	setAiring(t, st, 5, time.Now().Add(time.Hour))
	w := autoWatcher(t, st, fixedIndexer{results: releasesOf(4, 4)})
	if row := previewRow(t, w); row.State != "download" {
		t.Fatalf("row = %+v", row)
	}
	if _, ok := w.CheckedAt(1, 4); ok {
		t.Fatal("the preview counts as a check")
	}
	w.Poll(t.Context())
	if _, ok := w.CheckedAt(1, 4); !ok {
		t.Fatal("the check itself was not noted")
	}
}

func TestAFilmIsNotAnnouncedAsAnEpisode(t *testing.T) {
	st := prefetchStore(t)
	movie, one, current := "MOVIE", 1, "CURRENT"
	if _, err := st.ImportList(t.Context(), []store.Anime{{ID: 1, Romaji: "Suzume no Tojimari", Synonyms: "[]", Genres: "[]", Format: &movie, Episodes: &one,
		EndDate: time.Now().UTC().AddDate(0, 0, -1).Format(time.DateOnly)}},
		[]store.Entry{{ID: 11, AnimeID: 1, Status: &current}}, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	watcherWith(st, release(goodHash, "[Best] Suzume no Tojimari [1080p].mkv", 500)).Poll(context.Background())
	got := notifications(t, st)
	if len(got) != 1 || got[0].Title != "The film is available" {
		t.Fatalf("notifications = %+v, want the film", got)
	}
}
