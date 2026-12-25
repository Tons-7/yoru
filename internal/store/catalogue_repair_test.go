package store

import (
	"context"
	"testing"
	"time"

	"yoru/internal/metadata"
)

func TestAFilmKnownOnlyToTheCatalogueIsAFilmInItsFranchise(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedCatalogue(t, s, 1, "FINISHED", 12)
	seedCatalogue(t, s, 3, "RELEASING", 12)
	film := corpusEntry(2, "The Film")
	film.Kind, film.Episodes = "MOVIE", 1
	if _, err := s.SaveCorpus(ctx, []CorpusEntry{film}); err != nil {
		t.Fatal(err)
	}
	if _, err := s.w.Exec(`INSERT INTO franchise (anime_id, root_id, ordinal) VALUES (1,1,1), (2,1,2), (3,1,3)`); err != nil {
		t.Fatal(err)
	}
	f, err := s.Franchise(ctx, 3)
	if err != nil || len(f.Seasons) != 3 {
		t.Fatalf("franchise %+v, %v", f, err)
	}
	if got := deref(f.Seasons[1].Format); got != "MOVIE" {
		t.Errorf("the film's format is %q, so it counts as a season", got)
	}
}

func TestAMALOnlyShowFollowsANewPicture(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	entry := corpusEntry(-5, "Show")
	for _, picture := range []string{"https://a/old.jpg", "https://a/new.jpg"} {
		entry.Picture = picture
		if _, err := s.SaveCorpus(ctx, []CorpusEntry{entry}); err != nil {
			t.Fatal(err)
		}
		if err := s.EnsureAnime(ctx, -5); err != nil {
			t.Fatal(err)
		}
		if got := coverOf(t, s, -5); got != picture {
			t.Errorf("cover %q, want %q", got, picture)
		}
	}
	entry.Picture = ""
	if _, err := s.SaveCorpus(ctx, []CorpusEntry{entry}); err != nil {
		t.Fatal(err)
	}
	if got := coverOf(t, s, -5); got != "https://a/new.jpg" {
		t.Errorf("cover %q after a refresh without a picture", got)
	}
}

func TestAnUnknownMALOnlyShowTakesItsNameLater(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	if err := s.EnsureAnime(ctx, -5); err != nil {
		t.Fatal(err)
	}
	entry := corpusEntry(-5, "Real Name", "Another Name")
	entry.MalID = 5
	if _, err := s.SaveCorpus(ctx, []CorpusEntry{entry}); err != nil {
		t.Fatal(err)
	}
	if n := count(t, s, `SELECT count(*) FROM anime WHERE id = -5 AND title_romaji = 'Real Name' AND mal_id = 5
		AND format = 'TV' AND episode_count = 12 AND season_year = 2023`); n != 1 {
		t.Error("a show first saved without a name stays Unknown")
	}
}

func TestTheIndexKeepsOneOfTwoCopiesOfAShow(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	mal, ani := corpusEntry(-50, "Some Show"), corpusEntry(700, "Some Show")
	mal.MalID, ani.MalID = 50, 50
	alone := corpusEntry(-60, "Lonely Show")
	alone.MalID = 60
	if _, err := s.SaveCorpus(ctx, []CorpusEntry{mal, ani, alone}); err != nil {
		t.Fatal(err)
	}
	indexed := func() int {
		ix, err := s.BuildIndex(ctx)
		if err != nil {
			t.Fatal(err)
		}
		return ix.Len()
	}
	if n := indexed(); n != 2 {
		t.Errorf("%d shows indexed, want the AniList copy and the show only MyAnimeList has", n)
	}
	if err := s.MarkDead(ctx, []int{700}); err != nil {
		t.Fatal(err)
	}
	if n := indexed(); n != 3 {
		t.Errorf("%d shows indexed after AniList dropped its copy, want the MyAnimeList one back", n)
	}
}

func TestAnUnknownFillerRowNeverReplacesAKnownOne(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	kind := func() string {
		var kind string
		s.r.QueryRow(`SELECT kind FROM filler WHERE mal_id = 9 AND number = 1`).Scan(&kind)
		return kind
	}
	for _, step := range []struct{ save, want string }{{"unknown", "unknown"}, {"filler", "filler"}, {"unknown", "filler"}, {"manga-canon", "manga-canon"}} {
		if _, err := s.SaveFillers(ctx, []metadata.Filler{{MalID: 9, Episode: 1, Kind: step.save}}); err != nil {
			t.Fatal(err)
		}
		if got := kind(); got != step.want {
			t.Errorf("after %q the episode is %q, want %q", step.save, got, step.want)
		}
	}
}

func TestAFillerOrRecapMarkTakenBackIsForgotten(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	if _, err := s.SaveFillers(ctx, []metadata.Filler{{MalID: 9, Episode: 3, Kind: "filler"}}); err != nil {
		t.Fatal(err)
	}
	if _, err := s.SaveFlags(ctx, 9, []metadata.EpisodeFlags{{Episode: 1, Filler: true}, {Episode: 2, Recap: true}}); err != nil {
		t.Fatal(err)
	}
	if n := count(t, s, `SELECT count(*) FROM filler WHERE kind = 'filler' OR recap = 1`); n != 3 {
		t.Fatalf("%d marked episodes, want 3", n)
	}
	if _, err := s.SaveFlags(ctx, 9, nil); err != nil {
		t.Fatal(err)
	}
	if n := count(t, s, `SELECT count(*) FROM filler WHERE number < 3 AND (kind = 'filler' OR recap = 1)`); n != 0 {
		t.Errorf("%d episodes stay marked after MyAnimeList took it back", n)
	}
	if n := count(t, s, `SELECT count(*) FROM filler WHERE number = 3 AND kind = 'filler'`); n != 1 {
		t.Error("the filler list's own mark went too")
	}
}

func TestAFinishedShowLooksForNewPicturesOnceAMonth(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedCatalogue(t, s, 1, "FINISHED", 1)
	if _, err := s.SaveEpisodes(ctx, 1, []metadata.Episode{{Number: 1, TitleEN: "One", Image: "a.jpg"}}); err != nil {
		t.Fatal(err)
	}
	if s.EpisodesStale(ctx, 1, time.Hour) {
		t.Error("a complete show never fetched on its own is stale")
	}
	if err := s.MarkEpisodesFetched(ctx, 1, 1); err != nil {
		t.Fatal(err)
	}
	if s.EpisodesStale(ctx, 1, time.Hour) {
		t.Error("a complete show fetched just now is stale")
	}
	if _, err := s.w.Exec(`UPDATE corpus_source SET refreshed_at = unixepoch() - 31 * 86400`); err != nil {
		t.Fatal(err)
	}
	if !s.EpisodesStale(ctx, 1, time.Hour) {
		t.Error("a complete show is never looked at again, so its pictures break for good")
	}
}

func TestAShowWithNothingFoundIsTriedAgainInAnHour(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedCatalogue(t, s, 1, "RELEASING", 12)
	for _, c := range []struct {
		found int
		ago   time.Duration
		want  bool
	}{{0, 30 * time.Minute, true}, {0, 2 * time.Hour, false}, {4, 2 * time.Hour, true}, {4, 25 * time.Hour, false}} {
		if err := s.MarkSource(ctx, derivedKey(1), c.found); err != nil {
			t.Fatal(err)
		}
		if _, err := s.w.Exec(`UPDATE corpus_source SET refreshed_at = ?`, time.Now().Add(-c.ago).Unix()); err != nil {
			t.Fatal(err)
		}
		if got := s.EpisodesDerived(ctx, 1); got != c.want {
			t.Errorf("%d found %v ago: settled %v, want %v", c.found, c.ago, got, c.want)
		}
	}
}

func TestAMALShowGoesToTheCopyThatStillExists(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	mal, dead := corpusEntry(-50, "Some Show"), corpusEntry(700, "Some Show")
	mal.MalID, dead.MalID = 50, 50
	if _, err := s.SaveCorpus(ctx, []CorpusEntry{mal, dead}); err != nil {
		t.Fatal(err)
	}
	if got := s.AniListForMal(ctx, 50); got != 700 {
		t.Fatalf("show %d, want the AniList copy", got)
	}
	if err := s.MarkDead(ctx, []int{700}); err != nil {
		t.Fatal(err)
	}
	if got := s.AniListForMal(ctx, 50); got != -50 {
		t.Errorf("show %d, want the copy whose page opens", got)
	}
}

func TestManyMALShowsArePickedLikeOne(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	for _, id := range []int{50, 60} {
		mal, ani := corpusEntry(-id, "Some Show"), corpusEntry(id*10, "Some Show")
		mal.MalID, ani.MalID, ani.Year = id, id, 2001
		if _, err := s.SaveCorpus(ctx, []CorpusEntry{mal, ani}); err != nil {
			t.Fatal(err)
		}
	}
	if err := s.EnsureAnime(ctx, -60); err != nil {
		t.Fatal(err)
	}
	shows, err := s.ShowsForMal(ctx, []int{50, 60, 70})
	if err != nil {
		t.Fatal(err)
	}
	for _, id := range []int{50, 60} {
		if got := shows[id]; got.ID != id*10 || got.Year != 2001 || got.ID != s.AniListForMal(ctx, id) {
			t.Errorf("MyAnimeList show %d is %+v, want the AniList copy", id, got)
		}
	}
	if shows[70].ID != 0 {
		t.Errorf("an unknown show is %+v", shows[70])
	}
}

func TestAShowAniListLostIsNotAskedForAgain(t *testing.T) {
	s := airingAnime(t, 5, time.Now().Add(-3*time.Hour).Unix())
	ctx := context.Background()
	if _, err := s.w.Exec(`UPDATE anime SET status = 'RELEASING', synced_at = 0`); err != nil {
		t.Fatal(err)
	}
	if !s.AiringDue(ctx, 7) {
		t.Fatal("a show whose episode aired is not due")
	}
	if err := s.MarkDead(ctx, []int{7}); err != nil {
		t.Fatal(err)
	}
	if s.AiringDue(ctx, 7) {
		t.Error("a show AniList no longer has is asked for on every open")
	}
	if err := s.Revive(ctx, []int{7}); err != nil {
		t.Fatal(err)
	}
	if !s.AiringDue(ctx, 7) {
		t.Error("a show that came back is not due")
	}
}
