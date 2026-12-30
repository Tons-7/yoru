package store

import (
	"context"
	"testing"
)

func TestPrefsFallBackToDefaults(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()

	p, err := s.Prefs(ctx, 0)
	if err != nil {
		t.Fatal(err)
	}

	if got := p.String("playback.anime4k_mode"); got != "A" {
		t.Errorf("anime4k mode = %q, want the default", got)
	}
	for _, key := range []string{
		"playback.autonext", "playback.autoskip_op", "playback.autoskip_ed", "playback.anime4k",
	} {
		if p.Bool(key) {
			t.Errorf("%s should default off", key)
		}
	}
	if !p.Bool("playback.autoplay") {
		t.Error("auto play should default on in a new Yoru")
	}
	if got, want := p.Int64("cache.budget_bytes"), int64(5<<30); got != want {
		t.Errorf("cache budget = %d, want %d", got, want)
	}
	if got := p.Float("sync.progress_at"); got != 0.9 {
		t.Errorf("progress threshold = %v", got)
	}

	if got := p.String("audio.prefer"); got != "sub" {
		t.Errorf("audio preference = %q", got)
	}
}

func TestSkipModeReadsOldSwitches(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()

	for value, want := range map[string]string{
		"": SkipButton, "true": SkipAuto, "false": SkipButton, "auto": SkipAuto, "off": SkipOff, "button": SkipButton,
	} {
		if err := s.SetSetting(ctx, "playback.autoskip_op", value); err != nil {
			t.Fatal(err)
		}
		p, _ := s.Prefs(ctx, 0)
		if got := p.SkipMode("playback.autoskip_op"); got != want {
			t.Errorf("stored %q reads as %q, want %q", value, got, want)
		}
	}
}

func TestAnimePrefOverridesGlobal(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedAnime(t, s, 1)

	if err := s.SetSetting(ctx, "playback.anime4k_mode", "B"); err != nil {
		t.Fatal(err)
	}
	if err := s.SetAnimePref(ctx, 1, "playback.anime4k_mode", "C+A"); err != nil {
		t.Fatal(err)
	}

	global, _ := s.Prefs(ctx, 0)
	if got := global.String("playback.anime4k_mode"); got != "B" {
		t.Errorf("global = %q, want B", got)
	}

	perShow, _ := s.Prefs(ctx, 1)
	if got := perShow.String("playback.anime4k_mode"); got != "C+A" {
		t.Errorf("per-show = %q, want C+A", got)
	}

	other, _ := s.Prefs(ctx, 999)
	if got := other.String("playback.anime4k_mode"); got != "B" {
		t.Errorf("other show = %q, want the global value", got)
	}

	if err := s.SetAnimePref(ctx, 1, "playback.anime4k_mode", ""); err != nil {
		t.Fatal(err)
	}
	cleared, _ := s.Prefs(ctx, 1)
	if got := cleared.String("playback.anime4k_mode"); got != "B" {
		t.Errorf("after clearing = %q, want the global value back", got)
	}
}

func TestPrefsAllMergesDefaults(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()

	p, _ := s.Prefs(ctx, 0)
	all := p.All()

	for key := range Defaults {
		if _, ok := all[key]; !ok {
			t.Errorf("%q missing from the resolved set", key)
		}
	}
}

func TestBookmarks(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedAnime(t, s, 1)
	seedAnime(t, s, 2)

	if err := s.SetBookmark(ctx, 1, Bookmark{Favourite: true}); err != nil {
		t.Fatal(err)
	}
	if err := s.SetBookmark(ctx, 2, Bookmark{Favourite: true, Hidden: true}); err != nil {
		t.Fatal(err)
	}

	got, err := s.Bookmarks(ctx, Paging{Page: 1, PerPage: 50})
	if err != nil {
		t.Fatal(err)
	}
	if len(got.Items) != 1 || got.Items[0].ID != 1 {
		t.Fatalf("got %d bookmarks; hidden entries should be excluded", len(got.Items))
	}
	if got.Total != 1 {
		t.Errorf("total = %d, want 1", got.Total)
	}

	if err := s.SetBookmark(ctx, 1, Bookmark{Favourite: false}); err != nil {
		t.Fatal(err)
	}
	if got, _ = s.Bookmarks(ctx, Paging{Page: 1, PerPage: 50}); len(got.Items) != 0 {
		t.Fatalf("got %d bookmarks after unfavouriting", len(got.Items))
	}
}

func TestAShowYouTakeUpIsNoLongerNotInterested(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	yes := true
	for id := 1; id <= 4; id++ {
		seedAnime(t, s, id)
		if err := s.PatchBookmark(ctx, id, BookmarkPatch{Hidden: &yes}); err != nil {
			t.Fatal(err)
		}
	}
	if err := s.PatchBookmark(ctx, 1, BookmarkPatch{Favourite: &yes}); err != nil {
		t.Fatal(err)
	}
	if _, err := s.ApplyRemoteFavourites(ctx, []int{2}); err != nil {
		t.Fatal(err)
	}
	for id := 1; id <= 2; id++ {
		if b, _ := s.Bookmark(ctx, id); !b.Favourite || b.Hidden {
			t.Errorf("show %d = %+v, want a favourite that is no longer hidden", id, b)
		}
	}
	if err := s.SetListStatus(ctx, 3, StatusCurrent, -1); err != nil {
		t.Fatal(err)
	}
	shows, err := s.HiddenShows(ctx)
	if err != nil || len(shows) != 1 || shows[0].AnimeID != 4 {
		t.Errorf("not interested = %+v, %v; want only show 4", shows, err)
	}
	if ids, _ := s.HiddenIDs(ctx); len(ids) != 1 || !ids[4] {
		t.Errorf("hidden ids = %v, want only 4", ids)
	}
}

func TestNotInterestedFollowsTheTitleLanguage(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	english, yes := "Frieren", true
	if _, err := s.ImportList(ctx, []Anime{{ID: 1, Romaji: "Sousou no Frieren", English: &english}}, nil, ImportMerge); err != nil {
		t.Fatal(err)
	}
	if err := s.PatchBookmark(ctx, 1, BookmarkPatch{Hidden: &yes}); err != nil {
		t.Fatal(err)
	}
	for mode, want := range map[string]string{"english": "Frieren", "romaji": "Sousou no Frieren"} {
		if err := s.SetSetting(ctx, "display.titles", mode); err != nil {
			t.Fatal(err)
		}
		if shows, err := s.HiddenShows(ctx); err != nil || len(shows) != 1 || shows[0].Title != want {
			t.Errorf("with %s titles: %+v, %v; want %q", mode, shows, err, want)
		}
	}
}

func TestPatchBookmarkKeepsUntouchedFields(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedCatalogue(t, s, 1, "FINISHED", 12)
	note, yes := "gem", true

	if err := s.PatchBookmark(ctx, 1, BookmarkPatch{Note: &note}); err != nil {
		t.Fatal(err)
	}
	if err := s.PatchBookmark(ctx, 1, BookmarkPatch{Favourite: &yes}); err != nil {
		t.Fatal(err)
	}
	b, _ := s.Bookmark(ctx, 1)
	if !b.Favourite || b.Note != "gem" {
		t.Fatalf("bookmark = %+v, want favourite with the note kept", b)
	}

	empty := ""
	s.PatchBookmark(ctx, 1, BookmarkPatch{Note: &empty})
	if b, _ := s.Bookmark(ctx, 1); b.Note != "" || !b.Favourite {
		t.Fatalf("clearing the note: %+v", b)
	}
}

func TestRecentlyWatchedOrdersByLastPlayed(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedAnime(t, s, 1)
	seedAnime(t, s, 2)

	s.w.ExecContext(ctx, `INSERT INTO playback (anime_id, ep_key, position_s, last_played_at)
	                      VALUES (1,'1',100,1000), (2,'1',200,2000)`)

	got, err := s.RecentlyWatched(ctx, Paging{Page: 1, PerPage: 50})
	if err != nil {
		t.Fatal(err)
	}
	if len(got.Items) != 2 {
		t.Fatalf("got %d entries", len(got.Items))
	}
	if got.Items[0].ID != 2 {
		t.Fatalf("first entry is %d, want the most recently played", got.Items[0].ID)
	}
	if got.Items[0].Resume == nil || got.Items[0].Resume.Position != 200 {
		t.Fatalf("resume position missing: %+v", got.Items[0].Resume)
	}
}

func TestPaginationReportsMore(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()

	for id := 1; id <= 5; id++ {
		seedAnime(t, s, id)
		if err := s.SetBookmark(ctx, id, Bookmark{Favourite: true}); err != nil {
			t.Fatal(err)
		}
	}

	first, err := s.Bookmarks(ctx, Paging{Page: 1, PerPage: 2})
	if err != nil {
		t.Fatal(err)
	}
	if len(first.Items) != 2 {
		t.Fatalf("page 1 returned %d items, want the page size", len(first.Items))
	}
	if !first.HasMore {
		t.Error("page 1 of 5 should report more")
	}
	if first.Total != 5 {
		t.Errorf("total = %d, want 5", first.Total)
	}

	last, err := s.Bookmarks(ctx, Paging{Page: 3, PerPage: 2})
	if err != nil {
		t.Fatal(err)
	}
	if len(last.Items) != 1 {
		t.Fatalf("final page returned %d items", len(last.Items))
	}
	if last.HasMore {
		t.Error("the final page should not report more")
	}

	beyond, err := s.Bookmarks(ctx, Paging{Page: 99, PerPage: 2})
	if err != nil || len(beyond.Items) != 0 {
		t.Fatalf("beyond the end: %d items, err %v", len(beyond.Items), err)
	}
}

func TestLocalStateWorksForCorpusOnlyAnime(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()

	if _, err := s.SaveCorpus(ctx, []CorpusEntry{
		corpusEntry(154587, "Sousou no Frieren", "Frieren: Beyond Journey's End"),
	}); err != nil {
		t.Fatal(err)
	}

	if err := s.SetFollow(ctx, 154587, true); err != nil {
		t.Fatalf("follow a corpus-only anime: %v", err)
	}
	if err := s.SetBookmark(ctx, 154587, Bookmark{Favourite: true}); err != nil {
		t.Fatalf("bookmark a corpus-only anime: %v", err)
	}
	if err := s.SetAnimePref(ctx, 154587, "playback.anime4k_mode", "C+A"); err != nil {
		t.Fatalf("set a pref on a corpus-only anime: %v", err)
	}

	p, _ := s.Prefs(ctx, 154587)
	if got := p.String("playback.anime4k_mode"); got != "C+A" {
		t.Fatalf("override = %q, want C+A", got)
	}

	var title string
	if err := s.r.QueryRowContext(ctx,
		`SELECT title_romaji FROM anime WHERE id = 154587`).Scan(&title); err != nil {
		t.Fatal(err)
	}
	if title != "Sousou no Frieren" {
		t.Errorf("title = %q, want the primary corpus title", title)
	}

	if got, _ := s.Bookmarks(ctx, Paging{Page: 1, PerPage: 50}); len(got.Items) != 1 {
		t.Fatalf("got %d bookmarks", len(got.Items))
	}
}

func TestEnsureAnimeDoesNotClobberImportedRow(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()

	s.SaveCorpus(ctx, []CorpusEntry{corpusEntry(1, "Corpus Title")})
	s.w.ExecContext(ctx,
		`INSERT INTO anime (id, title_romaji, synced_at) VALUES (1, 'Imported Title', 99)`)

	if err := s.EnsureAnime(ctx, 1); err != nil {
		t.Fatal(err)
	}

	var title string
	var synced int
	s.r.QueryRowContext(ctx, `SELECT title_romaji, synced_at FROM anime WHERE id = 1`).Scan(&title, &synced)
	if title != "Imported Title" || synced != 99 {
		t.Fatalf("imported row was overwritten: %q synced=%d", title, synced)
	}
}

func seedAnime(t *testing.T, s *Store, id int) {
	t.Helper()
	_, err := s.w.Exec(
		`INSERT INTO anime (id, title_romaji, synced_at) VALUES (?, ?, 0)
		 ON CONFLICT DO NOTHING`, id, "Show")
	if err != nil {
		t.Fatal(err)
	}
}
