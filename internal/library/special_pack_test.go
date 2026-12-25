package library

import (
	"context"
	"errors"
	"strings"
	"testing"

	"yoru/internal/indexer"
	"yoru/internal/metadata"
	"yoru/internal/score"
	"yoru/internal/store"
	"yoru/internal/torrent"
)

const harborPack = "[Group] Star Harbor (Season 01) [BD 1080p] [Batch]"

func specialPacks(t *testing.T, st *store.Store, results ...indexer.Torrent) []score.Result {
	t.Helper()
	got := findIn(t, st, harborSpecial, 1, results...)
	return score.SpecialPacks(got.Results, score.DefaultPreferences())
}

func lengthOf(gigabytes float64, name string) torrent.File {
	return torrent.File{Name: "Pack/" + name, Length: int64(gigabytes * (1 << 30))}
}

func TestASpecialIsTakenOutOfASeasonPackOnlyWhenItsFileIsClear(t *testing.T) {
	packs := specialPacks(t, harborStore(t), sized("pack", harborPack, 90, 9))
	if len(packs) != 1 {
		t.Fatalf("%d packs offered, want the season pack", len(packs))
	}
	cases := []struct {
		name  string
		extra []torrent.File
		want  string
		err   error
	}{
		{"named after the special", []torrent.File{lengthOf(1, "[Group] Star Harbor - SP1.mkv"), lengthOf(1, "[Group] Star Harbor - Lantern Festival.mkv")}, "Lantern Festival", nil},
		{"the only special of the show", []torrent.File{lengthOf(1, "[Group] Star Harbor - S01SP01.mkv")}, "SP01", nil},
		{"episode zero named after it", []torrent.File{lengthOf(1, "[Group] Star Harbor - S00E01 - Lantern Festival.mkv")}, "S00E01", nil},
		{"no special inside", nil, "", errNotInside},
		{"an episode with the same title", []torrent.File{lengthOf(1, "[Group] Star Harbor - S01E13 - Lantern Festival.mkv")}, "", errNotInside},
		{"an unmarked extra", []torrent.File{lengthOf(1, "[Group] Star Harbor.mkv")}, "", errNotInside},
		{"two specials", []torrent.File{lengthOf(1, "[Group] Star Harbor - SP1.mkv"), lengthOf(1, "[Group] Star Harbor - SP2.mkv")}, "", errNotInside},
		{"a short clip", []torrent.File{lengthOf(0.05, "[Group] Star Harbor - SP1.mkv")}, "", errNotInside},
		{"over the size limit", []torrent.File{lengthOf(4, "[Group] Star Harbor - Lantern Festival.mkv")}, "", errTooLarge},
	}
	for _, c := range cases {
		f, _, err := automaticFile(append(seasonFiles(), c.extra...), packs[0])
		if !errors.Is(err, c.err) || !strings.Contains(f.Name, c.want) || (c.want == "") != (f.Name == "") {
			t.Errorf("%s: picked %q (%v), want %q (%v)", c.name, f.Name, err, c.want, c.err)
		}
	}
}

func TestAnUnnamedSpecialIsNotGuessedWhenTheShowHasMore(t *testing.T) {
	sp := append(seasonFiles(), lengthOf(1, "[Group] Star Harbor - SP1.mkv"))
	for name, more := range map[string]store.Anime{
		"another special": entryOf(4, "OVA", "Star Harbor: Winter Lights", "", "2017-01-01", 1, 24),
		"another season":  seriesEntry(4, "Star Harbor 2nd Season", "", "2017-01-01", 12),
	} {
		st := linkedStore(t, []store.Anime{
			entryOf(harborShow, "TV", "Star Harbor", "", "2015-01-01", 12, 24),
			entryOf(harborSpecial, "SPECIAL", "Star Harbor: Lantern Festival", "", "2016-06-01", 1, 24),
			more,
		}, "SIDE_STORY", "SEQUEL")
		packs := specialPacks(t, st, sized("pack", harborPack, 90, 9))
		if len(packs) != 1 {
			t.Fatalf("%s: %d packs offered", name, len(packs))
		}
		if f, _, err := automaticFile(sp, packs[0]); err == nil {
			t.Errorf("%s: picked %q for the special", name, f.Name)
		}
	}
}

func TestASeasonPackIsOnlyOpenedForASpecialWithNoReleaseOfItsOwn(t *testing.T) {
	st := harborStore(t)
	low, high := sized("low", strings.ReplaceAll(harborPack, "1080p", "720p"), 200, 9), sized("high", harborPack, 20, 9)
	own := sized("own", "[Group] Star Harbor - Lantern Festival [720p]", 5, 0.4)
	if packs := specialPacks(t, st, low, high, own); len(packs) != 0 {
		t.Errorf("%d packs offered though the special has its own release", len(packs))
	}
	if packs := specialPacks(t, st, low, high); len(packs) != 2 || packs[0].Torrent.InfoHash != "high" {
		t.Errorf("packs = %+v, want the 1080p one first", packs)
	}
	got := findIn(t, st, harborSpecial, 1, low, high)
	if got.Best != nil {
		t.Errorf("a pack nobody looked into counts as the special's release: %q", got.Best.Torrent.Title)
	}
	if film := findIn(t, st, harborFilm, 1, high); len(score.SpecialPacks(film.Results, score.DefaultPreferences())) != 0 {
		t.Error("a season pack was offered for a film")
	}
}

func TestPlayAndDownloadTakeASpecialOutOfItsPack(t *testing.T) {
	ctx := context.Background()
	ready := func(t *testing.T, extra ...torrent.File) (*Playback, *fakeEngine) {
		t.Helper()
		engine := newFakeEngine()
		engine.packs = map[string][]torrent.File{goodHash: append(seasonFiles(), extra...)}
		p := newPlayback(t, engine, []indexer.Torrent{sized(goodHash, harborPack, 90, 9)})
		if _, err := p.store.ImportList(ctx, []store.Anime{
			entryOf(101, "TV", "Star Harbor", "", "2015-01-01", 12, 24),
			entryOf(102, "SPECIAL", "Star Harbor: Lantern Festival", "", "2016-06-01", 1, 24),
		}, nil, store.ImportMerge); err != nil {
			t.Fatal(err)
		}
		return withFetcher(p), engine
	}
	special := lengthOf(1, "[Group] Star Harbor - Lantern Festival.mkv")
	ask := PlayRequest{AnimeID: 102, Episode: 1, Prefs: score.DefaultPreferences()}

	p, _ := ready(t, special)
	session, err := p.Start(ctx, ask)
	if err != nil || session.FileIndex != 12 || session.InfoHash != goodHash {
		t.Fatalf("play = %+v, %v; want file 12 of the pack", session, err)
	}
	p.finder = NewFinder(p.store, fixedIndexer{}, discard())
	if session, err = p.Start(ctx, ask); err != nil || session.FileIndex != 12 {
		t.Fatalf("opened again = %+v, %v; want the same file without a search", session, err)
	}

	p, _ = ready(t, lengthOf(1, "[Group] Star Harbor - SP1 - Lantern Festival.mkv"), lengthOf(1, "[Group] Star Harbor - S01E13 - Lantern Festival.mkv"))
	if _, err := p.store.SaveEpisodes(ctx, 102, []metadata.Episode{{Number: 1, TitleEN: "Lantern Festival"}}); err != nil {
		t.Fatal(err)
	}
	for _, when := range []string{"first", "again"} {
		if session, err = p.Start(ctx, ask); err != nil || session.FileIndex != 12 {
			t.Fatalf("opened %s = %+v, %v; want the special, not the episode sharing its title", when, session, err)
		}
	}

	p, _ = ready(t, special)
	if _, _, err := p.prefetch.fetch(ctx, 102, 1, 0, ask.Prefs, true); err != nil {
		t.Fatal(err)
	}
	if rec, ok, _ := p.store.TorrentForEpisode(ctx, 102, "1"); !ok || rec.FileIndex != 12 {
		t.Errorf("download recorded %+v, want file 12", rec)
	}

	p, engine := ready(t, lengthOf(4, "[Group] Star Harbor - Lantern Festival.mkv"))
	if _, err := p.Start(ctx, ask); err == nil || !strings.Contains(err.Error(), "larger than the automatic size limit") {
		t.Errorf("play said %v, want the size limit", err)
	}
	if _, _, err := p.prefetch.fetch(ctx, 102, 1, 0, ask.Prefs, true); err == nil || !strings.Contains(err.Error(), "larger than the automatic size limit") {
		t.Errorf("download said %v, want the size limit", err)
	}

	p, bare := ready(t)
	var none *NoRelease
	if _, _, err := p.prefetch.fetch(ctx, 102, 1, 0, ask.Prefs, true); !errors.As(err, &none) {
		t.Errorf("download said %v, want no release found", err)
	}
	if _, err := p.Start(ctx, ask); err == nil {
		t.Error("play took an episode of the show for the special")
	}
	if len(engine.added)+len(bare.added) != 0 {
		t.Errorf("added %v %v though nothing fit", engine.added, bare.added)
	}
}
