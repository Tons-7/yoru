package store

import (
	"context"
	"testing"
)

func hasFollow(list []Follow, animeID int) bool {
	for _, f := range list {
		if f.AnimeID == animeID {
			return true
		}
	}
	return false
}

func TestAutoDownloadShowsAreWatched(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedAnime(t, s, 1)
	seedAnime(t, s, 2)

	if err := s.SetAnimePref(ctx, 2, "autodownload.enabled", "true"); err != nil {
		t.Fatal(err)
	}

	follows, err := s.Follows(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if hasFollow(follows, 1) {
		t.Error("an unfollowed show with no auto-download is being watched")
	}
	if !hasFollow(follows, 2) {
		t.Fatal("a show picked for auto-download is not being watched")
	}
}

func TestAutoDownloadIsNotDuplicatedForAFollowedShow(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedAnime(t, s, 1)

	if err := s.SetFollow(ctx, 1, true); err != nil {
		t.Fatal(err)
	}
	if err := s.SetAnimePref(ctx, 1, "autodownload.enabled", "true"); err != nil {
		t.Fatal(err)
	}

	follows, err := s.Follows(ctx)
	if err != nil {
		t.Fatal(err)
	}
	seen := 0
	for _, f := range follows {
		if f.AnimeID == 1 {
			seen++
		}
	}
	if seen != 1 {
		t.Fatalf("show listed %d times, want once", seen)
	}
}

func TestAShowSaysWhetherYoruLooksForIt(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	id := 0
	for _, status := range []string{"", "CURRENT", "REPEATING", "PLANNING", "PAUSED", "COMPLETED", "DROPPED"} {
		for _, followed := range []bool{false, true} {
			for _, auto := range []string{"", "true", "false"} {
				for _, want := range []string{"", "4"} {
					for _, mute := range []string{"", "false"} {
						id++
						seedAnime(t, s, id)
						if status != "" {
							if _, err := s.w.Exec(`INSERT INTO list_entry (id, anime_id, status) VALUES (?, ?, ?)`, id, id, status); err != nil {
								t.Fatal(err)
							}
						}
						if err := s.SetFollow(ctx, id, followed); err != nil {
							t.Fatal(err)
						}
						for key, value := range map[string]string{
							"autodownload.enabled": auto, "autodownload.want": want, "notify.enabled": mute,
						} {
							if err := s.SetAnimePref(ctx, id, key, value); err != nil {
								t.Fatal(err)
							}
						}
					}
				}
			}
		}
	}
	looked := map[int]bool{}
	for _, f := range mustFollows(t, s) {
		looked[f.AnimeID] = true
	}
	for i := 1; i <= id; i++ {
		got, err := s.FollowOf(ctx, i)
		if err != nil {
			t.Fatal(err)
		}
		if got.Tracked != looked[i] {
			var status string
			s.r.QueryRow(`SELECT coalesce((SELECT status FROM list_entry WHERE anime_id = ?), '')`, i).Scan(&status)
			t.Errorf("show %d (%s): tracked %v, but the watcher looks for it: %v", i, status, got.Tracked, looked[i])
		}
	}
	if len(looked) == 0 || len(looked) == id {
		t.Fatalf("%d of %d shows are looked for, which tests nothing", len(looked), id)
	}
}

func TestPerAnimeAutoDownloadOverridesTheGlobal(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedAnime(t, s, 1)
	seedAnime(t, s, 2)

	if err := s.SetSetting(ctx, "autodownload.enabled", "false"); err != nil {
		t.Fatal(err)
	}
	if err := s.SetAnimePref(ctx, 1, "autodownload.enabled", "true"); err != nil {
		t.Fatal(err)
	}

	on, err := s.Prefs(ctx, 1)
	if err != nil {
		t.Fatal(err)
	}
	if !on.Bool("autodownload.enabled") {
		t.Error("the show that opted in reads as off")
	}

	off, err := s.Prefs(ctx, 2)
	if err != nil {
		t.Fatal(err)
	}
	if off.Bool("autodownload.enabled") {
		t.Error("a show that did not opt in reads as on")
	}
}
