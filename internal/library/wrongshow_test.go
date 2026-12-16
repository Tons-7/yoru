package library

import (
	"context"
	"io"
	"log/slog"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"yoru/internal/indexer"
	"yoru/internal/score"
	"yoru/internal/store"
	"yoru/internal/torrent"
)

func monsterStore(t *testing.T) *store.Store {
	t.Helper()
	st := prefetchStore(t)
	episodes := 74
	if _, err := st.ImportList(context.Background(),
		[]store.Anime{{
			ID: 19, Romaji: "MONSTER", Synonyms: `["Potwór"]`,
			Genres: "[]", Episodes: &episodes,
		}}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	return st
}

func findMonster(t *testing.T, results []indexer.Torrent, episode int) Candidates {
	t.Helper()
	st := monsterStore(t)
	f := NewFinder(st, fixedIndexer{results: results},
		slog.New(slog.NewTextHandler(io.Discard, nil)))

	got, err := f.Find(context.Background(), Request{
		AnimeID: 19, Episode: episode, Season: 1, Prefs: score.DefaultPreferences(),
	})
	if err != nil {
		t.Fatal(err)
	}
	return got
}

func TestOtherShowsNeverWinTheEpisode(t *testing.T) {
	got := findMonster(t, []indexer.Torrent{
		release("1111111111111111111111111111111111111111",
			"[Erai-raws] Monogatari Series - Off and Monster Season - 01 [1080p][Multiple Subtitle]", 900),
		release("2222222222222222222222222222222222222222",
			"[Erai-raws] Re-Monster - 01 [1080p][Multiple Subtitle]", 800),
		release("3333333333333333333333333333333333333333",
			"[sam] Monster (2004) - 01 (DVD 572p HEVC x265 10-bit AC-3) [Dual-Audio]", 48),
	}, 1)

	if got.Best == nil {
		t.Fatal("nothing was picked; the show's own release should have been")
	}
	if !strings.Contains(got.Best.Torrent.Title, "[sam] Monster (2004)") {
		t.Fatalf("picked %q, want the show itself", got.Best.Torrent.Title)
	}
}

func TestEpisodeNumbersIgnoreOtherShows(t *testing.T) {
	st := monsterStore(t)
	f := NewFinder(st, fixedIndexer{results: []indexer.Torrent{
		release("2222222222222222222222222222222222222222",
			"[Erai-raws] Re-Monster - 12 [1080p][Multiple Subtitle]", 800),
		release("3333333333333333333333333333333333333333",
			"[sam] Monster (2004) - 03 (DVD 572p HEVC x265 10-bit AC-3) [Dual-Audio]", 48),
	}}, discard())

	got, err := f.EpisodeNumbers(context.Background(), 19)
	if err != nil {
		t.Fatal(err)
	}
	if len(got) != 1 || got[0] != 3 {
		t.Fatalf("numbers = %v, want only the show's own 3", got)
	}
}

func TestEpisodeNumbersOfALaterCourSkipContinuedNumbering(t *testing.T) {
	st := prefetchStore(t)
	ctx := context.Background()
	tv, twelve := "TV", 12
	if _, err := st.ImportList(ctx, []store.Anime{
		{ID: 49, Romaji: "SPY x FAMILY", Format: &tv, StartDate: "2022-04-09", Episodes: &twelve, Genres: "[]"},
		{ID: 50, Romaji: "SPY x FAMILY Season 2", Format: &tv, StartDate: "2023-10-07", Genres: "[]"},
	}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	if err := st.SaveRelations(ctx, nil, []store.Relation{{AnimeID: 49, RelatedID: 50, Kind: "SEQUEL"}}); err != nil {
		t.Fatal(err)
	}
	if _, err := st.RebuildFranchisesFor(ctx, nil, nil); err != nil {
		t.Fatal(err)
	}
	f := NewFinder(st, fixedIndexer{results: []indexer.Torrent{
		release("2222222222222222222222222222222222222222", "[SubsPlease] Spy x Family - 30 (1080p) [ABCD1234].mkv", 800),
		release("3333333333333333333333333333333333333333", "[SubsPlease] Spy x Family Season 2 - 05 (1080p).mkv", 400),
	}}, discard())

	got, err := f.EpisodeNumbers(context.Background(), 50)
	if err != nil {
		t.Fatal(err)
	}
	if len(got) != 1 || got[0] != 5 {
		t.Fatalf("numbers = %v, want only the cour's own 5", got)
	}
}

func TestOtherShowsAreKeptButBlocked(t *testing.T) {
	got := findMonster(t, []indexer.Torrent{
		release("1111111111111111111111111111111111111111",
			"[EMBER] Monster Girl Doctor (2020) (Season 1) [BDRip] [1080p Dual Audio HEVC]", 900),
		release("3333333333333333333333333333333333333333",
			"[CBM] Monster 1-74 Complete (Dual Audio) [DVDRip-480p-8bit]", 200),
	}, 30)

	if len(got.Results) != 2 {
		t.Fatalf("got %d results, want both kept for the picker", len(got.Results))
	}

	var blocked, ok int
	for _, r := range got.Results {
		if strings.Contains(r.Torrent.Title, "Monster Girl Doctor") {
			blocked++
			if r.AutoPick {
				t.Error("another show was eligible for automatic selection")
			}
			if !strings.Contains(r.Blocked, "different show") {
				t.Errorf("blocked = %q, want it to name the real problem", r.Blocked)
			}
			continue
		}
		ok++
		if !r.AutoPick {
			t.Errorf("the show's own release was blocked: %q", r.Blocked)
		}
	}
	if blocked != 1 || ok != 1 {
		t.Fatalf("blocked %d and allowed %d, want one of each", blocked, ok)
	}
}

func TestUnnumberedPackOfAnotherShowCannotAnswer(t *testing.T) {
	got := findMonster(t, []indexer.Torrent{
		release("1111111111111111111111111111111111111111",
			"[ZeroBuild] Re:Monster (S01) (Season 1) (BD 1080p HEVC 10-bit Opus) [Dual Audio]", 900),
	}, 30)

	if got.Best != nil {
		t.Fatalf("picked %q for an episode it cannot hold", got.Best.Torrent.Title)
	}
}

func TestNothingIsPickedWhenOnlyOtherShowsAreFound(t *testing.T) {
	got := findMonster(t, []indexer.Torrent{
		release("1111111111111111111111111111111111111111",
			"[somedroplet] Pokémon Horizons / Pocket Monsters (2023) - 074", 900),
		release("2222222222222222222222222222222222222222",
			"[flowernal] Pocket Monsters (2023) - 074v2 [1080p] [HEVC]", 700),
	}, 74)

	if got.Best != nil {
		t.Fatalf("picked %q, want nothing", got.Best.Torrent.Title)
	}
	if len(got.Results) != 2 {
		t.Errorf("got %d results, want them kept for the picker", len(got.Results))
	}
}

func TestHeldReleaseOfAnotherShowIsNotReused(t *testing.T) {
	st := monsterStore(t)
	ctx := context.Background()

	if err := st.RecordTorrent(ctx, store.TorrentRecord{
		InfoHash: "1111111111111111111111111111111111111111",
		Name:     "[Erai-raws] Monogatari Series - Off and Monster Season - 01 [1080p]",
		AnimeID:  19, EpKey: "1", FilePath: "wrong.mkv", TotalSize: 100,
	}); err != nil {
		t.Fatal(err)
	}
	if heldNamesShow(ctx, st, 19, "[Erai-raws] Monogatari Series - Off and Monster Season - 01 [1080p]") {
		t.Error("a recorded release of another show was accepted as held")
	}
	if !heldNamesShow(ctx, st, 19, "[sam] Monster (2004) - 01 (DVD 572p)") {
		t.Error("the show's own held release was rejected")
	}
}

func TestAHeldReleaseNamedByItsSiteTitleStands(t *testing.T) {
	st := prefetchStore(t)
	ctx := context.Background()
	english := "I've Been Killing Slimes for 300 Years and Maxed Out My Level Season 2"
	if _, err := st.ImportList(ctx, []store.Anime{{ID: 143337, Romaji: "Slime Taoshite 300-nen, Shiranai Uchi ni Level Max ni Nattemashita: Sono Ni",
		English: &english, Synonyms: "[]", Genres: "[]"}}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	hash := "2222222222222222222222222222222222222222"
	inside := "[Erai-raws] slime300 S2 - 05 [1080p CR WEB-DL AVC AAC][MultiSub][26C3DF01].mkv"
	if err := st.RecordTorrent(ctx, store.TorrentRecord{
		InfoHash: hash, Name: inside, AnimeID: 143337, EpKey: "5", FilePath: inside, TotalSize: 100,
	}); err != nil {
		t.Fatal(err)
	}
	p := NewPrefetcher(st, nil, nil, slog.New(slog.NewTextHandler(io.Discard, nil)))
	if _, ok := p.held(ctx, 143337, 5); ok {
		t.Fatal("a short file name alone was taken as naming the show")
	}

	site := "[Erai-raws] Slime Taoshite 300-nen Shiranai Uchi ni Level Max ni Nattemashita Sono Ni - 05 [1080p CR WEB-DL AVC AAC][MultiSub][26C3DF01]"
	if err := st.RecordTorrent(ctx, store.TorrentRecord{
		InfoHash: hash, Name: inside, Title: site, AnimeID: 143337, EpKey: "5", FilePath: inside, TotalSize: 100,
	}); err != nil {
		t.Fatal(err)
	}
	if _, ok := p.held(ctx, 143337, 5); !ok {
		t.Fatal("a download whose site title names the show was not taken as held, so playing it searched again")
	}
	if err := st.RecordTorrent(ctx, store.TorrentRecord{
		InfoHash: hash, Name: inside, AnimeID: 143337, EpKey: "5", FilePath: inside, TotalSize: 100,
	}); err != nil {
		t.Fatal(err)
	}
	if rec, ok, _ := st.PlayableForEpisode(ctx, 143337, "5"); !ok || rec.Title != site {
		t.Fatalf("title = %q after a record without one, want it kept", rec.Title)
	}
}

func TestDownloadFetchesAfreshWhenTheHeldReleaseIsAnotherShow(t *testing.T) {
	engine := newFakeEngine()
	srv := httptest.NewServer(engine.handler())
	t.Cleanup(srv.Close)

	st := monsterStore(t)
	ctx := context.Background()
	wrong := "1111111111111111111111111111111111111111"
	if err := st.RecordTorrent(ctx, store.TorrentRecord{
		InfoHash: wrong, Name: "[Erai-raws] Monogatari Series - Off and Monster Season - 01 [1080p]",
		AnimeID: 19, EpKey: "1", FilePath: "wrong.mkv", TotalSize: 100,
	}); err != nil {
		t.Fatal(err)
	}

	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	finder := NewFinder(st, fixedIndexer{results: []indexer.Torrent{
		release("3333333333333333333333333333333333333333",
			"[sam] Monster (2004) - 01 (DVD 572p HEVC x265 10-bit AC-3) [Dual-Audio]", 48),
	}}, log)
	p := NewPrefetcher(st, finder, torrent.NewClient(srv.URL), log)
	p.Download(ctx, 19, 1, 1, score.DefaultPreferences(), time.Second)

	engine.mu.Lock()
	added := len(engine.added)
	engine.mu.Unlock()
	if added != 1 {
		t.Errorf("added %d torrents, want the real episode fetched", added)
	}
	entries, _ := st.CacheEntries(ctx)
	for _, e := range entries {
		if e.InfoHash == wrong && e.Kept {
			t.Error("the other show's file was pinned as kept")
		}
	}
}

func TestDownloadWalksPastADeadRelease(t *testing.T) {
	engine := newFakeEngine(deadHash)
	srv := httptest.NewServer(engine.handler())
	t.Cleanup(srv.Close)

	st := monsterStore(t)
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	finder := NewFinder(st, fixedIndexer{results: []indexer.Torrent{
		release(deadHash, "[sam] Monster (2004) - 01 (DVD 572p HEVC x265 10-bit AC-3) [Dual-Audio]", 900),
		release(goodHash, "[Other] Monster (2004) - 01 [1080p].mkv", 40),
	}}, log)
	p := NewPrefetcher(st, finder, torrent.NewClient(srv.URL), log)

	p.Download(context.Background(), 19, 1, 1, score.DefaultPreferences(), time.Second)

	engine.mu.Lock()
	added := append([]string{}, engine.added...)
	engine.mu.Unlock()
	if len(added) != 1 || !strings.Contains(added[0], goodHash) {
		t.Fatalf("added = %v, want the live release after the dead one failed", added)
	}
}

func TestAReleasePickedByHandIsNeverSecondGuessed(t *testing.T) {
	st := monsterStore(t)
	ctx := context.Background()
	if err := st.RecordTorrent(ctx, store.TorrentRecord{
		InfoHash: "1111111111111111111111111111111111111111",
		Name:     "[Group] Some Naming AniList Never Heard Of - 01 [1080p]",
		AnimeID:  19, EpKey: "1", FilePath: "ep1.mkv", TotalSize: 100, Manual: true,
	}); err != nil {
		t.Fatal(err)
	}

	p := NewPrefetcher(st, nil, nil, slog.New(slog.NewTextHandler(io.Discard, nil)))
	if _, ok := p.held(ctx, 19, 1); !ok {
		t.Error("a hand-picked release was discarded for its name")
	}

	if err := st.RecordTorrent(ctx, store.TorrentRecord{
		InfoHash: "1111111111111111111111111111111111111111",
		Name:     "[Group] Some Naming AniList Never Heard Of - 01 [1080p]",
		AnimeID:  19, EpKey: "1", FilePath: "ep1.mkv", TotalSize: 100,
	}); err != nil {
		t.Fatal(err)
	}
	rec, ok, err := st.TorrentForEpisode(ctx, 19, "1")
	if err != nil || !ok || !rec.Manual {
		t.Fatalf("record = %+v, %v, %v, want the manual flag kept", rec, ok, err)
	}
}

func TestHeldReleaseStandsWithoutTitles(t *testing.T) {
	st := prefetchStore(t)
	ctx := context.Background()

	if !heldNamesShow(ctx, st, 404, "anything at all") {
		t.Error("an unknown show should not invalidate what is held")
	}
	if !heldNamesShow(ctx, st, 404, "") {
		t.Error("an unnamed record should stand")
	}

	if err := st.EnsureAnime(ctx, 405); err != nil {
		t.Fatal(err)
	}
	if !heldNamesShow(ctx, st, 405, "[Group] Whatever - 01 [1080p].mkv") {
		t.Error("the Unknown placeholder was taken as evidence")
	}
}
