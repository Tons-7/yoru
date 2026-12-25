package store

import (
	"context"
	"fmt"
	"testing"
	"time"

	"yoru/internal/metadata"
)

func TestTheFinaleFollowsWhereYouAreInTheNextEntry(t *testing.T) {
	for name, c := range map[string]struct {
		status   string
		progress int
		rewatch  bool
		want     string
	}{
		"not on the list": {"", 0, false, "[{2 1}]"},
		"dropped":         {"DROPPED", 3, false, "[{3 1}]"},
		"five in":         {"CURRENT", 5, false, "[{2 6}]"},
		"seen already":    {"COMPLETED", 12, false, "[]"},
		"a rewatch":       {"COMPLETED", 12, true, "[{2 1}]"},
	} {
		s := newTestStore(t)
		ctx := context.Background()
		for id := 1; id <= 3; id++ {
			seedCatalogue(t, s, id, "FINISHED", 12)
			if _, err := s.w.Exec(`INSERT INTO franchise (anime_id, root_id, ordinal) VALUES (?,1,?)`, id, id); err != nil {
				t.Fatal(err)
			}
		}
		if c.status != "" {
			if _, err := s.w.Exec(`INSERT INTO list_entry (id, anime_id, status, progress) VALUES (20, 2, ?, ?)`, c.status, c.progress); err != nil {
				t.Fatal(err)
			}
		}
		if c.rewatch {
			if _, err := s.w.Exec(`INSERT INTO list_entry (id, anime_id, status, progress) VALUES (10, 1, 'REPEATING', 11)`); err != nil {
				t.Fatal(err)
			}
		}
		after := func(when string) {
			t.Helper()
			picks, _, err := s.PlayOrder(ctx, 1, 12, 1)
			if err != nil || fmt.Sprint(picks) != c.want {
				t.Errorf("%s, %s: %v, %v; want %s", name, when, picks, err, c.want)
			}
		}
		after("before the finale counts")
		if _, err := s.MarkWatched(ctx, 1, 12); err != nil {
			t.Fatal(err)
		}
		after("after the finale counts")
	}
}

func TestAnEndlessShowGoesPastTheCountInTheTitleList(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	if _, err := s.SaveCorpus(ctx, []CorpusEntry{{AniListID: 21, Kind: "TV", Episodes: 1168,
		Titles: []CorpusTitle{{Text: "Endless", Kind: "primary"}}}}); err != nil {
		t.Fatal(err)
	}
	if _, err := s.w.Exec(`INSERT INTO anime (id, title_romaji, status, next_episode, next_airing_at, synced_at)
		VALUES (21, 'Endless', 'RELEASING', 1181, ?, 0)`, time.Now().Add(48*time.Hour).Unix()); err != nil {
		t.Fatal(err)
	}
	for after, want := range map[int]int{1167: 1168, 1168: 1169, 1179: 1180, 1180: 0} {
		if got, err := s.NextEpisode(ctx, 21, after); err != nil || got != want {
			t.Errorf("after %d: %d, %v; want %d", after, got, err, want)
		}
	}
	if limit, firm := s.EpisodeLimit(ctx, 21); limit != 1181 || firm {
		t.Errorf("limit %d, firm %v; want 1181 and more to come", limit, firm)
	}
	if _, err := s.w.Exec(`UPDATE anime SET status = 'FINISHED', next_episode = NULL, next_airing_at = NULL WHERE id = 21`); err != nil {
		t.Fatal(err)
	}
	if got, _ := s.NextEpisode(ctx, 21, 1168); got != 0 {
		t.Errorf("a finished show goes on to episode %d", got)
	}
}

func TestContinueWatchingPassesOverFiller(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedFillerShow(t, s)
	if _, err := s.MarkWatched(ctx, 1, 1); err != nil {
		t.Fatal(err)
	}
	offered := func() int {
		t.Helper()
		items := continuing(t, s)
		if len(items) != 1 {
			return 0
		}
		if r := items[0].Resume; r != nil && r.Episode != nil {
			if r.Position != 0 {
				t.Errorf("episode %d reads as started", *r.Episode)
			}
			return *r.Episode
		}
		return items[0].Progress + 1
	}
	if got := offered(); got != 2 {
		t.Errorf("filler kept: episode %d offered, want 2", got)
	}
	s.SetSetting(ctx, "playback.skip_filler", "true")
	if got := offered(); got != 4 {
		t.Errorf("filler skipped: episode %d offered, want 4", got)
	}
	if err := s.DismissResume(ctx, 1, "4"); err != nil {
		t.Fatal(err)
	}
	if got := offered(); got != 0 {
		t.Errorf("hidden, yet episode %d is still offered", got)
	}
	if err := s.UndismissResume(ctx, 1, "4"); err != nil {
		t.Fatal(err)
	}
	s.SaveFillers(ctx, []metadata.Filler{{MalID: 900, Episode: 4, Kind: "filler"}, {MalID: 900, Episode: 5, Kind: "filler"}, {MalID: 900, Episode: 6, Kind: "filler"}})
	if got := offered(); got != 2 {
		t.Errorf("only filler left: episode %d offered, want the plain next one", got)
	}
}
