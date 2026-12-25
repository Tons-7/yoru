package library

import (
	"context"
	"io"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"yoru/internal/anilist"
	"yoru/internal/db"
	"yoru/internal/store"
)

func seasonOf(id int, romaji, format, status string) store.Season {
	return store.Season{ID: id, Romaji: romaji, Format: &format, Status: &status}
}

func named(id int, romaji, english string, year int) store.Season {
	s := seasonOf(id, romaji, "TV", "FINISHED")
	if english != "" {
		s.English = &english
	}
	if year > 0 {
		s.Year = &year
	}
	return s
}

func TestShowSeasonsCountsSeasonsNotEntries(t *testing.T) {
	type place struct{ id, season, total int }
	for name, c := range map[string]struct {
		entries []store.Season
		want    []place
	}{
		"parts, an OVA and an unreleased season": {[]store.Season{
			seasonOf(1, "Shingeki no Kyojin", "TV", "FINISHED"),
			seasonOf(2, "Shingeki no Kyojin: Kuinaki Sentaku", "OVA", "FINISHED"),
			seasonOf(3, "Shingeki no Kyojin Season 2", "TV", "FINISHED"),
			seasonOf(4, "Shingeki no Kyojin Season 3", "TV", "FINISHED"),
			seasonOf(5, "Shingeki no Kyojin Season 3 Part 2", "TV", "FINISHED"),
			seasonOf(6, "Shingeki no Kyojin: The Final Season", "TV", "RELEASING"),
			seasonOf(7, "Shingeki no Kyojin Season 5", "TV", "NOT_YET_RELEASED"),
		}, []place{{1, 1, 4}, {2, 0, 0}, {3, 2, 4}, {4, 3, 4}, {5, 3, 4}, {6, 4, 4}, {7, 5, 5}, {99, 0, 0}}},
		"parts with names of their own": {[]store.Season{
			named(1, "BLEACH", "Bleach", 2004),
			named(2, "BLEACH: Sennen Kessen-hen", "BLEACH: Thousand-Year Blood War", 2022),
			named(3, "BLEACH: Sennen Kessen-hen - Ketsubetsu-tan", "BLEACH: Thousand-Year Blood War - The Separation", 2023),
			named(4, "BLEACH: Sennen Kessen-hen - Soukoku-tan", "BLEACH: Thousand-Year Blood War - The Conflict", 2024),
			named(5, "BLEACH: Sennen Kessen-hen - Kashin-tan", "BLEACH: Thousand-Year Blood War - The Calamity", 2026),
		}, []place{{1, 1, 2}, {2, 2, 2}, {3, 2, 2}, {5, 2, 2}}},
		"series numbered as parts, years apart": {[]store.Season{
			named(1, "Lupin III", "Lupin the 3rd", 1971),
			named(2, "Lupin III: Part II", "Lupin the 3rd Part 2", 1977),
			named(3, "Lupin III: Part III", "Lupin the Third Part 3", 1984),
			named(4, "Lupin III: PART IV", "Lupin the 3rd Part IV", 2015),
			named(5, "Lupin III: PART 5", "Lupin the 3rd Part V", 2018),
			named(6, "Lupin III: PART 6", "LUPIN THE 3rd PART 6", 2021),
		}, []place{{1, 1, 6}, {2, 2, 6}, {6, 6, 6}}},
		"a part named only in English": {[]store.Season{
			named(1, "Tokyo Revengers", "", 2021),
			named(2, "Tokyo Revengers: Seiya Kessen-hen", "Tokyo Revengers Season 2", 2023),
			named(3, "Tokyo Revengers: Tenjiku-hen", "Tokyo Revengers Season 2 Part 2", 2023),
			named(4, "Tokyo Revengers: Santen Sensou-hen", "Tokyo Revengers: War of the Three Titans Arc", 2026),
		}, []place{{2, 2, 3}, {3, 2, 3}, {4, 3, 3}}},
		"the number inside the title": {[]store.Season{
			named(1, "Mushoku Tensei: Isekai Ittara Honki Dasu", "Mushoku Tensei: Jobless Reincarnation", 2021),
			named(2, "Mushoku Tensei: Isekai Ittara Honki Dasu Part 2", "Mushoku Tensei: Jobless Reincarnation Cour 2", 2021),
			named(3, "Mushoku Tensei II: Isekai Ittara Honki Dasu", "Mushoku Tensei: Jobless Reincarnation Season 2", 2023),
		}, []place{{1, 1, 2}, {2, 1, 2}, {3, 2, 2}}},
		"a second season named after a dash": {[]store.Season{
			named(1, "Chuunibyou demo Koi ga Shitai!", "Love, Chunibyo & Other Delusions", 2012),
			named(2, "Chuunibyou demo Koi ga Shitai! Ren", "Love, Chunibyo & Other Delusions - Heart Throb -", 2014),
		}, []place{{1, 1, 2}, {2, 2, 2}}},
		"one season in uneven parts": {[]store.Season{
			named(1, "Tensei Shitara Slime Datta Ken", "", 2018),
			named(2, "Tensei Shitara Slime Datta Ken 2nd Season Part 1 & 2", "", 2021),
			named(3, "Tensei Shitara Slime Datta Ken 2nd Season Part 3", "", 2022),
		}, []place{{1, 1, 2}, {2, 2, 2}, {3, 2, 2}}},
		"another show in the chain": {[]store.Season{
			named(1, "Dragon Ball", "", 1986),
			named(2, "Dragon Ball Z", "", 1989),
			named(3, "Dragon Ball Super", "", 2015),
		}, []place{{1, 0, 0}, {2, 0, 0}, {3, 0, 0}}},
		"two shows in one chain": {[]store.Season{
			named(1, "Fate/Zero", "", 2011),
			named(2, "Fate/Zero 2nd Season", "Fate/Zero Season 2", 2012),
			named(3, "Fate/stay night", "", 2014),
		}, []place{{1, 1, 2}, {2, 2, 2}, {3, 0, 0}}},
		"a first entry marked TV": {[]store.Season{
			named(1, "JoJo no Kimyou na Bouken (TV)", "JoJo's Bizarre Adventure (TV)", 2012),
			named(2, "JoJo no Kimyou na Bouken: Stardust Crusaders", "JoJo's Bizarre Adventure: Stardust Crusaders", 2014),
			named(3, "JoJo no Kimyou na Bouken: Stardust Crusaders - Egypt-hen", "JoJo's Bizarre Adventure: Stardust Crusaders - Battle in Egypt", 2015),
			named(4, "JoJo no Kimyou na Bouken: Diamond wa Kudakenai", "JoJo's Bizarre Adventure: Diamond is Unbreakable", 2016),
		}, []place{{1, 1, 3}, {2, 2, 3}, {3, 2, 3}, {4, 3, 3}}},
		"a first entry marked with its year": {[]store.Season{
			named(1, "Rurouni Kenshin: Meiji Kenkaku Romantan (2023)", "Rurouni Kenshin (2023)", 2023),
			named(2, "Rurouni Kenshin: Meiji Kenkaku Romantan - Kyoto Douran", "Rurouni Kenshin - Kyoto Disturbance", 2024),
		}, []place{{1, 1, 2}, {2, 2, 2}}},
		"a first entry called 1st Season": {[]store.Season{
			named(1, "Fruits Basket: 1st Season", "Fruits Basket (2019)", 2019),
			named(2, "Fruits Basket: 2nd Season", "Fruits Basket Season 2", 2020),
			named(3, "Fruits Basket: The Final", "Fruits Basket The Final Season", 2021),
		}, []place{{1, 1, 3}, {2, 2, 3}, {3, 3, 3}}},
		"a first entry called Season 1 in English only": {[]store.Season{
			named(1, "Natsume Yuujinchou", "Natsume's Book of Friends Season 1", 2008),
			named(2, "Zoku Natsume Yuujinchou", "Natsume's Book of Friends Season 2", 2009),
		}, []place{{1, 1, 2}, {2, 2, 2}}},
		"an earlier season missing": {[]store.Season{
			named(1, "Show", "", 2019),
			named(2, "Show Season 3", "", 2023),
		}, []place{{1, 0, 0}, {2, 0, 0}}},
		"alone, but not the first": {[]store.Season{named(1, "Show Season 2", "", 2023)}, []place{{1, 0, 0}}},
		"alone":                    {[]store.Season{named(1, "Mob Psycho 100", "", 2016)}, []place{{1, 1, 1}}},
	} {
		for _, want := range c.want {
			if season, total := showSeasons(store.Franchise{Seasons: c.entries}, want.id); season != want.season || total != want.total {
				t.Errorf("%s: entry %d is season %d of %d, want %d of %d", name, want.id, season, total, want.season, want.total)
			}
		}
	}
}

func quickSeasons(t *testing.T) {
	t.Helper()
	old := seasonsSettle
	seasonsSettle = time.Millisecond
	t.Cleanup(func() { seasonsSettle = old })
}

func TestSeasonsAsksOnceForAShowItDoesNotKnow(t *testing.T) {
	quickSeasons(t)
	var asked atomic.Int32
	al := relationsServer(t, map[int]string{
		1: media(1, edge("SEQUEL", 2, "TV")),
		2: media(2, edge("PREQUEL", 1, "TV")),
		5: media(5),
	}, &asked)
	st := prefetchStore(t)
	ctx := context.Background()
	second := tvEntry(2, "2021-01-01")
	second.Romaji = "Show 1 Season 2"
	for _, a := range []store.Anime{tvEntry(1, "2020-01-01"), second, tvEntry(5, "2020-01-01")} {
		if _, err := st.ImportList(ctx, []store.Anime{a}, nil, store.ImportMerge); err != nil {
			t.Fatal(err)
		}
	}
	r := NewRelations(st, al, discard())

	if season, total, err := r.Seasons(ctx, 1); err != nil || season != 1 || total != 2 {
		t.Fatalf("season %d of %d, %v; want 1 of 2", season, total, err)
	}
	walked := asked.Load()
	if season, total, err := r.Seasons(ctx, 2); err != nil || season != 2 || total != 2 {
		t.Fatalf("season %d of %d, %v; want 2 of 2", season, total, err)
	}
	if asked.Load() != walked {
		t.Error("a known show was asked for again")
	}
	for range 2 {
		if season, total, err := r.Seasons(ctx, 5); err != nil || season != 1 || total != 1 {
			t.Fatalf("a show alone is season %d of %d, %v; want 1 of 1", season, total, err)
		}
	}
	if asked.Load() != walked+1 {
		t.Errorf("a show alone was asked for %d times, want once", asked.Load()-walked)
	}
}

func TestSeasonsAsksNothingWhenThePointerMovesOn(t *testing.T) {
	var asked atomic.Int32
	al := relationsServer(t, map[int]string{1: media(1)}, &asked)
	st := prefetchStore(t)
	if _, err := st.ImportList(context.Background(), []store.Anime{tvEntry(1, "2020-01-01")}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	ctx, cancel := context.WithTimeout(context.Background(), 20*time.Millisecond)
	defer cancel()
	if _, _, err := NewRelations(st, al, discard()).Seasons(ctx, 1); err == nil {
		t.Error("a lookup given up on still answered")
	}
	if asked.Load() != 0 {
		t.Errorf("AniList was asked %d times for a card passed over", asked.Load())
	}
}

func TestSeasonsStaysUnknownWhenAniListSkipsTheShow(t *testing.T) {
	quickSeasons(t)
	var asked atomic.Int32
	al := relationsServer(t, map[int]string{}, &asked)
	st := prefetchStore(t)
	if _, err := st.ImportList(context.Background(), []store.Anime{tvEntry(1, "2020-01-01")}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	if season, total, err := NewRelations(st, al, discard()).Seasons(context.Background(), 1); err == nil {
		t.Errorf("answered season %d of %d without knowing", season, total)
	}
}

func TestALookupStartedIsFinishedAfterThePointerLeaves(t *testing.T) {
	quickSeasons(t)
	asking, answer := make(chan struct{}, 9), make(chan struct{})
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		asking <- struct{}{}
		<-answer
		body, _ := io.ReadAll(r.Body)
		reply := ""
		if strings.Contains(string(body), "Relations") {
			reply = media(1, edge("SEQUEL", 2, "TV"))
			if !idIn(string(body), 1) {
				reply = media(2, edge("PREQUEL", 1, "TV"))
			}
		}
		io.WriteString(w, `{"data":{"Page":{"media":[`+reply+`]}}}`)
	}))
	t.Cleanup(srv.Close)
	al := anilist.New(discard(), anilist.WithEndpoint(srv.URL), anilist.WithoutRateLimit())
	st := prefetchStore(t)
	second := tvEntry(2, "2021-01-01")
	second.Romaji = "Show 1 Season 2"
	if _, err := st.ImportList(context.Background(), []store.Anime{tvEntry(1, "2020-01-01"), second}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	r := NewRelations(st, al, discard())

	ctx, leave := context.WithCancel(context.Background())
	left := make(chan error, 1)
	go func() {
		_, _, err := r.Seasons(ctx, 1)
		left <- err
	}()
	<-asking
	leave()
	if err := <-left; err == nil {
		t.Error("the card that closed still got an answer")
	}
	close(answer)
	eventually(t, "the lookup to finish after the card closed", func() bool {
		_, known, _ := r.savedSeasons(context.Background(), 1)
		return known
	})
	if season, total, err := r.Seasons(context.Background(), 1); err != nil || season != 1 || total != 2 {
		t.Errorf("season %d of %d, %v; want 1 of 2", season, total, err)
	}
	r.lookup <- struct{}{}
}

func TestSeasonsWaitsForNamesItDoesNotHave(t *testing.T) {
	quickSeasons(t)
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		body, _ := io.ReadAll(r.Body)
		if !strings.Contains(string(body), "Relations") {
			io.WriteString(w, `{"errors":[{"message":"busy"}]}`)
			return
		}
		io.WriteString(w, `{"data":{"Page":{"media":[`+media(1, edge("SEQUEL", 2, "TV"))+`]}}}`)
	}))
	t.Cleanup(srv.Close)
	al := anilist.New(discard(), anilist.WithEndpoint(srv.URL), anilist.WithoutRateLimit())
	st := prefetchStore(t)
	if _, err := st.ImportList(context.Background(), []store.Anime{tvEntry(1, "2020-01-01")}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	r := NewRelations(st, al, discard())
	if season, total, err := r.Seasons(context.Background(), 1); err == nil {
		t.Errorf("answered season %d of %d with an entry it knows nothing about", season, total)
	}
}

type oldAnswers struct{ body string }

func (o oldAnswers) LoadAnswer(context.Context, string) ([]byte, time.Time, bool) {
	return []byte(o.body), time.Now().Add(-10 * 24 * time.Hour), true
}

func (oldAnswers) SaveAnswer(context.Context, string, []byte) error { return nil }

func TestAnOldCountIsRefreshedFromAniListNotFromTheSavedAnswer(t *testing.T) {
	quickSeasons(t)
	var asked atomic.Int32
	al := relationsServer(t, map[int]string{
		1: media(1, edge("SEQUEL", 2, "TV")),
		2: media(2, edge("PREQUEL", 1, "TV")),
	}, &asked)
	al.SetArchive(oldAnswers{`{"Page":{"media":[` + media(1) + `]}}`})
	st := prefetchStore(t)
	ctx := context.Background()
	second := tvEntry(2, "2021-01-01")
	second.Romaji = "Show 1 Season 2"
	if _, err := st.ImportList(ctx, []store.Anime{tvEntry(1, "2020-01-01"), second}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	page, _ := anilist.WithServed(ctx)
	anilist.NoteSaved(page, time.Now().Add(-48*time.Hour))
	if season, total, err := NewRelations(st, al, discard()).Seasons(page, 1); err != nil || season != 1 || total != 2 {
		t.Errorf("season %d of %d, %v; want 1 of 2 from a live answer", season, total, err)
	}
}

func TestAShowYoruNeverSavedStillGetsItsSeason(t *testing.T) {
	quickSeasons(t)
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		body, _ := io.ReadAll(r.Body)
		id := 1
		if idIn(string(body), 2) {
			id = 2
		}
		reply := `{"id":` + itoa(id) + `,"title":{"romaji":"Show ` + itoa(id) + `"},"format":"TV","status":"FINISHED","episodes":12}`
		if strings.Contains(string(body), "Relations") {
			reply = media(1)
			if id == 2 {
				reply = media(2, edge("SIDE_STORY", 3, "OVA"))
			}
		}
		io.WriteString(w, `{"data":{"Page":{"media":[`+reply+`]}}}`)
	}))
	t.Cleanup(srv.Close)
	al := anilist.New(discard(), anilist.WithEndpoint(srv.URL), anilist.WithoutRateLimit())
	st := prefetchStore(t)
	ctx := context.Background()
	for _, id := range []int{1, 2} {
		if _, err := st.SaveCorpus(ctx, []store.CorpusEntry{{AniListID: id, Kind: "TV", Episodes: 12,
			Titles: []store.CorpusTitle{{Text: "Show " + itoa(id), Kind: "primary"}}}}); err != nil {
			t.Fatal(err)
		}
		if season, total, err := NewRelations(st, al, discard()).Seasons(ctx, id); err != nil || season != 1 || total != 1 {
			t.Errorf("show %d is season %d of %d, %v; want 1 of 1", id, season, total, err)
		}
	}
}

func TestAnOldCountIsShownWhileItIsRefreshed(t *testing.T) {
	quickSeasons(t)
	var asked atomic.Int32
	al := relationsServer(t, map[int]string{1: media(1)}, &asked)
	conn, err := db.Open(filepath.Join(t.TempDir(), "test.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { conn.Close() })
	if err := conn.Migrate(); err != nil {
		t.Fatal(err)
	}
	st := store.New(conn)
	ctx := context.Background()
	if _, err := st.ImportList(ctx, []store.Anime{tvEntry(1, "2020-01-01")}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	if err := st.MarkRelationsFetched(ctx, []int{1}); err != nil {
		t.Fatal(err)
	}
	if _, err := conn.W.ExecContext(ctx, `UPDATE relation_fetch SET fetched_at = unixepoch() - 30*24*3600`); err != nil {
		t.Fatal(err)
	}
	r := NewRelations(st, al, discard())
	page, told := anilist.WithServed(ctx)
	if season, total, err := r.Seasons(page, 1); err != nil || season != 1 || total != 1 {
		t.Fatalf("season %d of %d, %v; want the saved 1 of 1", season, total, err)
	}
	if !told.Refreshing() {
		t.Error("the page isn't told that a newer count is on its way")
	}
	eventually(t, "the old count to be refreshed", func() bool { return !st.RelationsStale(ctx, 1, relationsMaxAge) })
	r.lookup <- struct{}{}
	page, told = anilist.WithServed(ctx)
	if _, _, err := r.Seasons(page, 1); err != nil || told.Refreshing() {
		t.Errorf("err %v, still refreshing %v; want the corrected count to be final", err, told.Refreshing())
	}
}
