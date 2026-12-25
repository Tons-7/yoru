package store

import (
	"context"
	"slices"
	"testing"
	"time"
)

func TestASavedShowWhoseEpisodeAiredStaysDueForItsCheck(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	status := "RELEASING"
	aired, next := int(time.Now().Unix())-60, 5
	if _, err := s.w.Exec(`INSERT INTO anime (id, title_romaji, status, next_episode, next_airing_at, synced_at)
		VALUES (9, 'Show', 'RELEASING', 5, ?, ?)`, aired, aired-3600); err != nil {
		t.Fatal(err)
	}
	pop := 99
	if _, err := s.ImportList(ctx, []Anime{{ID: 9, Romaji: "Show", Status: &status, NextEpisode: &next,
		NextAiringAt: &aired, Popularity: &pop}}, nil, ImportMerge); err != nil {
		t.Fatal(err)
	}
	ids, err := s.StaleAiring(ctx, time.Now(), 10)
	if err != nil || !slices.Contains(ids, 9) {
		t.Fatalf("stale airing = %v %v: a save hid the aired episode's check", ids, err)
	}
}

func TestAnswersRoundTripAndPrune(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()

	body := []byte(`{"Page":{"media":[{"id":1}]}}`)
	if err := s.SaveAnswer(ctx, "k1", body); err != nil {
		t.Fatal(err)
	}
	got, at, ok := s.LoadAnswer(ctx, "k1")
	if !ok || string(got) != string(body) || time.Since(at) > time.Minute {
		t.Fatalf("got %q at %v ok=%v", got, at, ok)
	}
	if _, _, ok := s.LoadAnswer(ctx, "missing"); ok {
		t.Fatal("a missing answer loaded")
	}

	if err := s.SaveAnswer(ctx, "k2", body); err != nil {
		t.Fatal(err)
	}
	if _, err := s.w.ExecContext(ctx, `UPDATE http_cache SET fetched_at = 1 WHERE url = 'k1'`); err != nil {
		t.Fatal(err)
	}
	if err := s.PruneAnswers(ctx, time.Now().Add(-time.Hour), 10); err != nil {
		t.Fatal(err)
	}
	if _, _, ok := s.LoadAnswer(ctx, "k1"); ok {
		t.Error("an answer past its age was kept")
	}
	if _, _, ok := s.LoadAnswer(ctx, "k2"); !ok {
		t.Error("a recent answer was pruned")
	}
}

func TestAnimeRecordSkipsStubs(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()

	status, english := "RELEASING", "Frieren"
	next, at := 5, int(time.Now().Add(time.Hour).Unix())
	if _, err := s.ImportList(ctx, []Anime{{
		ID: 7, Romaji: "Sousou no Frieren", English: &english, Status: &status,
		Genres: `["Fantasy"]`, Studios: `["Madhouse"]`, StartDate: "2023-09-29",
		NextEpisode: &next, NextAiringAt: &at,
	}}, nil, ImportMerge); err != nil {
		t.Fatal(err)
	}
	a, synced, ok, err := s.AnimeRecord(ctx, 7)
	if err != nil || !ok {
		t.Fatalf("record: ok=%v err=%v", ok, err)
	}
	if a.Romaji != "Sousou no Frieren" || *a.English != english || a.Studios != `["Madhouse"]` ||
		a.StartDate != "2023-09-29" || *a.NextEpisode != 5 || time.Since(synced) > time.Minute {
		t.Fatalf("record read back wrong: %+v", a)
	}

	if _, err := s.w.ExecContext(ctx, `INSERT INTO anime (id, title_romaji, synced_at) VALUES (8, 'Unknown', 0)`); err != nil {
		t.Fatal(err)
	}
	if _, _, ok, _ := s.AnimeRecord(ctx, 8); ok {
		t.Error("a stub row passed for a record")
	}
}

func TestStaleAiringPicksShowsPastDue(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	now := time.Now().Unix()

	for _, row := range []struct {
		id             int
		status         string
		nextAt, synced int64
	}{
		{1, "RELEASING", now - 600, now - 3600},
		{2, "RELEASING", now + 3600, now - 600},
		{3, "RELEASING", now + 3600, now - 7*3600},
		{4, "NOT_YET_RELEASED", now + 86400, now - 7*3600},
		{5, "NOT_YET_RELEASED", now + 86400, now - 25*3600},
		{6, "FINISHED", 0, now - 90*86400},
		{7, "RELEASING", now - 600, now - 60},
	} {
		var nextAt any
		if row.nextAt != 0 {
			nextAt = row.nextAt
		}
		if _, err := s.w.ExecContext(ctx,
			`INSERT INTO anime (id, title_romaji, status, next_airing_at, synced_at) VALUES (?, 'x', ?, ?, ?)`,
			row.id, row.status, nextAt, row.synced); err != nil {
			t.Fatal(err)
		}
	}

	ids, err := s.StaleAiring(ctx, time.Now(), 10)
	if err != nil {
		t.Fatal(err)
	}
	slices.Sort(ids)
	if !slices.Equal(ids, []int{1, 3, 5}) {
		t.Fatalf("due = %v, want [1 3 5]", ids)
	}
	if first, _ := s.StaleAiring(ctx, time.Now(), 1); !slices.Equal(first, []int{1}) {
		t.Errorf("a passed broadcast should come first, got %v", first)
	}

	for _, q := range []string{
		`INSERT INTO anime (id, title_romaji, synced_at) VALUES (20, 'listed', 0), (21, 'favourite', 0), (22, 'only seen', 0), (-5, 'by hand', 0), (23, 'gone', 0)`,
		`INSERT INTO list_entry (id, anime_id, status, progress, remote_updated_at, local_updated_at) VALUES (1, 20, 'COMPLETED', 1, 0, 0), (2, -5, 'CURRENT', 1, 0, 0), (3, 23, 'CURRENT', 1, 0, 0)`,
		`INSERT INTO user_anime (anime_id, favourite, updated_at) VALUES (21, 1, 0)`,
	} {
		if _, err := s.w.ExecContext(ctx, q); err != nil {
			t.Fatal(err)
		}
	}
	if err := s.MarkDead(ctx, []int{23}); err != nil {
		t.Fatal(err)
	}
	ids, err = s.StaleAiring(ctx, time.Now(), 10)
	if err != nil {
		t.Fatal(err)
	}
	if len(ids) != 5 || ids[0] != 1 {
		t.Fatalf("due = %v, want the passed broadcast first", ids)
	}
	last := slices.Sorted(slices.Values(ids[3:]))
	if !slices.Equal(last, []int{20, 21}) {
		t.Errorf("listed shows without details = %v, want [20 21] after the due ones", last)
	}
}

func TestAScoreAlreadyOnAniListComesInAfterAPush(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedCatalogue(t, s, 1, "RELEASING", 12)
	if _, err := s.MarkWatched(ctx, 1, 3); err != nil {
		t.Fatal(err)
	}
	if err := s.ClearDirtyAt(ctx, 1, 900, 500, entryOf(t, s, 1).Changed); err != nil {
		t.Fatal(err)
	}
	status, notes := "CURRENT", "good"
	remote := Entry{ID: 900, AnimeID: 1, Status: &status, Progress: 3, Score: 80, Repeat: 1, Notes: &notes, UpdatedAt: 500}
	for range 2 {
		if _, err := s.ImportList(ctx, nil, []Entry{remote}, ImportMerge); err != nil {
			t.Fatal(err)
		}
	}
	if e := entryOf(t, s, 1); e.Score != 80 || e.Repeat != 1 || e.Progress != 3 || e.Dirty {
		t.Errorf("after the import: %+v", e)
	}
}

func TestNotInCorpusAndRevive(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()

	if _, err := s.SaveCorpus(ctx, []CorpusEntry{{AniListID: 1, Titles: []CorpusTitle{{Text: "One", Kind: "primary"}}}}); err != nil {
		t.Fatal(err)
	}
	missing, err := s.NotInCorpus(ctx, []int{1, 2})
	if err != nil || !slices.Equal(missing, []int{2}) {
		t.Fatalf("missing = %v, %v", missing, err)
	}

	if err := s.MarkDead(ctx, []int{2}); err != nil {
		t.Fatal(err)
	}
	if err := s.Revive(ctx, []int{2}); err != nil {
		t.Fatal(err)
	}
	known, _ := s.KnownIDs(ctx)
	if _, dead := known[2]; dead {
		t.Error("revived id still marked dead")
	}
}
