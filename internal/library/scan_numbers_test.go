package library

import (
	"context"
	"path/filepath"
	"testing"

	"yoru/internal/metadata"
	"yoru/internal/store"
)

func scanNamed(t *testing.T, corpus []store.CorpusEntry, rows map[int][]metadata.Episode, watching int, names ...string) map[string]store.LocalFile {
	t.Helper()
	s, st := newScanner(t)
	ctx := context.Background()
	if _, err := st.SaveCorpus(ctx, corpus); err != nil {
		t.Fatal(err)
	}
	for id, eps := range rows {
		if _, err := st.ImportList(ctx, []store.Anime{{ID: id, Romaji: corpus[0].Titles[0].Text, Synonyms: "[]", Genres: "[]"}}, nil, store.ImportMerge); err != nil {
			t.Fatal(err)
		}
		if _, err := st.SaveEpisodes(ctx, id, eps); err != nil {
			t.Fatal(err)
		}
	}
	if watching > 0 {
		current := "CURRENT"
		if _, err := st.ImportList(ctx, []store.Anime{{ID: watching, Romaji: corpus[0].Titles[0].Text, Synonyms: "[]", Genres: "[]"}},
			[]store.Entry{{ID: 1, AnimeID: watching, Status: &current}}, store.ImportMerge); err != nil {
			t.Fatal(err)
		}
	}
	ix, err := st.BuildIndex(ctx)
	if err != nil {
		t.Fatal(err)
	}
	root := realTempDir(t)
	setRoots(t, st, root)
	for _, name := range names {
		write(t, filepath.Join(root, filepath.FromSlash(name)), minEpisodeBytes+1)
	}
	if _, err := s.Scan(ctx, ix); err != nil {
		t.Fatal(err)
	}
	files, err := st.LocalFiles(ctx, 0, false, store.Paging{Page: 1, PerPage: 100})
	if err != nil {
		t.Fatal(err)
	}
	out := map[string]store.LocalFile{}
	for _, f := range files.Items {
		rel, _ := filepath.Rel(root, f.Path)
		out[filepath.ToSlash(rel)] = f
	}
	return out
}

func corpusShow(id int, kind string, titles ...string) store.CorpusEntry {
	c := store.CorpusEntry{AniListID: id, Kind: kind, Episodes: 12}
	for i, title := range titles {
		k := "primary"
		if i > 0 {
			k = "synonym"
		}
		c.Titles = append(c.Titles, store.CorpusTitle{Text: title, Kind: k})
	}
	return c
}

func wantFile(t *testing.T, files map[string]store.LocalFile, name string, anime, episode int) {
	t.Helper()
	f, ok := files[name]
	if !ok {
		t.Errorf("%s was not kept", name)
		return
	}
	if f.AnimeID != anime || anime > 0 && f.Episode != episode {
		t.Errorf("%s: show %d episode %d, want show %d episode %d", name, f.AnimeID, f.Episode, anime, episode)
	}
}

func TestASpecialInTheFolderIsNotTheShowsEpisode(t *testing.T) {
	files := scanNamed(t, []store.CorpusEntry{corpusShow(1, "TV", "Bocchi the Rock!"), corpusShow(2, "OVA", "Hoshi no Koe")}, nil, 0,
		"Bocchi the Rock!/Specials/Bocchi the Rock! - S00E01 - Extra.mkv",
		"Bocchi the Rock!/Season 1/Bocchi the Rock! - S01E01.mkv",
		"Hoshi no Koe - S00E01.mkv")
	wantFile(t, files, "Bocchi the Rock!/Specials/Bocchi the Rock! - S00E01 - Extra.mkv", 0, 0)
	wantFile(t, files, "Bocchi the Rock!/Season 1/Bocchi the Rock! - S01E01.mkv", 1, 1)
	wantFile(t, files, "Hoshi no Koe - S00E01.mkv", 2, 1)
}

func TestALongShowsSeasonsKeepTheirOwnEpisodes(t *testing.T) {
	long := corpusShow(1, "TV", "One Piece")
	long.Episodes = 0
	files := scanNamed(t, []store.CorpusEntry{long}, map[int][]metadata.Episode{1: {
		{Number: 1, TvdbNumber: 1, Season: 1}, {Number: 5, TvdbNumber: 5, Season: 1},
		{Number: 1089, TvdbNumber: 1, Season: 22}, {Number: 1093, TvdbNumber: 5, Season: 22},
	}}, 0, "One Piece - S01E05.mkv", "One Piece - S22E05.mkv", "One Piece - S22E1089.mkv", "One Piece - S23E05.mkv", "One Piece - 05.mkv",
		"One Piece/Season 22/05.mkv", "One Piece/Season 22/01 - Luffy.mkv", "One Piece/Season 22/One Piece - 1089.mkv", "One Piece/Season 23/05.mkv", "One Piece/Season 1/05.mkv")
	wantFile(t, files, "One Piece/Season 22/05.mkv", 1, 1093)
	wantFile(t, files, "One Piece/Season 22/01 - Luffy.mkv", 1, 1089)
	wantFile(t, files, "One Piece/Season 22/One Piece - 1089.mkv", 1, 1089)
	wantFile(t, files, "One Piece/Season 23/05.mkv", 0, 0)
	wantFile(t, files, "One Piece/Season 1/05.mkv", 1, 5)
	wantFile(t, files, "One Piece - S01E05.mkv", 1, 5)
	wantFile(t, files, "One Piece - S22E05.mkv", 1, 1093)
	wantFile(t, files, "One Piece - S22E1089.mkv", 1, 1089)
	wantFile(t, files, "One Piece - S23E05.mkv", 0, 0)
	wantFile(t, files, "One Piece - 05.mkv", 1, 5)
}

func TestASecondSeasonFileIsNotFiledUnderTheFirst(t *testing.T) {
	shows := []store.CorpusEntry{corpusShow(1, "TV", "Kimetsu no Yaiba"), corpusShow(2, "TV", "Kimetsu no Yaiba: Yuukaku-hen")}
	rows := map[int][]metadata.Episode{
		1: {{Number: 1, TvdbNumber: 1, Season: 1}, {Number: 2, TvdbNumber: 2, Season: 1}},
		2: {{Number: 1, TvdbNumber: 1, Season: 2}, {Number: 2, TvdbNumber: 2, Season: 2}},
	}
	files := scanNamed(t, shows, rows, 0,
		"Kimetsu no Yaiba - S02E01.mkv", "Kimetsu no Yaiba - S01E01.mkv", "Kimetsu no Yaiba Yuukaku-hen - S02E01.mkv")
	wantFile(t, files, "Kimetsu no Yaiba - S02E01.mkv", 0, 0)
	wantFile(t, files, "Kimetsu no Yaiba - S01E01.mkv", 1, 1)
	wantFile(t, files, "Kimetsu no Yaiba Yuukaku-hen - S02E01.mkv", 2, 1)
}

func TestSeasonFoldersTakeTheShowsNameFromAbove(t *testing.T) {
	files := scanNamed(t, []store.CorpusEntry{
		corpusShow(1, "TV", "Sousou no Frieren"), corpusShow(2, "TV", "Sousou no Frieren 2nd Season"),
		corpusShow(3, "TV", "Monster"), corpusShow(4, "TV", "86"),
	}, nil, 0,
		"Sousou no Frieren/Season 1/01.mkv",
		"Sousou no Frieren/Season 2/05.mkv",
		"Sousou no Frieren/Season 1/S01E03 - Monster.mkv",
		"Sousou no Frieren/04 - Monster.mkv",
		"Sousou no Frieren/06. The Journey's End.mkv",
		"Sousou no Frieren/Monster - 07.mkv",
		"Elsewhere/S01E08 - Monster.mkv",
		"86/86 - 05.mkv",
		"Season 1/09.mkv")
	wantFile(t, files, "Sousou no Frieren/Season 1/01.mkv", 1, 1)
	wantFile(t, files, "Sousou no Frieren/Season 2/05.mkv", 2, 5)
	wantFile(t, files, "Sousou no Frieren/Season 1/S01E03 - Monster.mkv", 1, 3)
	wantFile(t, files, "Sousou no Frieren/04 - Monster.mkv", 1, 4)
	wantFile(t, files, "Sousou no Frieren/06. The Journey's End.mkv", 1, 6)
	wantFile(t, files, "Sousou no Frieren/Monster - 07.mkv", 3, 7)
	wantFile(t, files, "Elsewhere/S01E08 - Monster.mkv", 3, 8)
	wantFile(t, files, "86/86 - 05.mkv", 4, 5)
	wantFile(t, files, "Season 1/09.mkv", 0, 0)
}

func TestAPlainNumberAfterTheNameIsItsSeason(t *testing.T) {
	files := scanNamed(t, []store.CorpusEntry{
		corpusShow(1, "TV", "One Punch Man"), corpusShow(2, "TV", "One Punch Man 2nd Season"),
		corpusShow(3, "TV", "Kaiju No. 8"),
	}, nil, 1, "[Group] One Punch Man 2 - 05 [1080p].mkv", "[Group] One Punch Man - 05 [1080p].mkv", "[Group] Kaiju No. 8 - 05 [1080p].mkv")
	wantFile(t, files, "[Group] One Punch Man 2 - 05 [1080p].mkv", 2, 5)
	wantFile(t, files, "[Group] One Punch Man - 05 [1080p].mkv", 1, 5)
	wantFile(t, files, "[Group] Kaiju No. 8 - 05 [1080p].mkv", 3, 5)
}

func TestWatchingTheFirstSeasonDoesNotClaimTheSecondsFiles(t *testing.T) {
	files := scanNamed(t, []store.CorpusEntry{
		corpusShow(1, "TV", "Sousou no Frieren"), corpusShow(2, "TV", "Sousou no Frieren 2nd Season"),
	}, nil, 1, "[Group] Sousou no Frieren S2 - 05.mkv", "[Group] Sousou no Frieren - 05.mkv", "[Group] Sousou no Frieren S1 - 06.mkv")
	wantFile(t, files, "[Group] Sousou no Frieren S2 - 05.mkv", 2, 5)
	wantFile(t, files, "[Group] Sousou no Frieren - 05.mkv", 1, 5)
	wantFile(t, files, "[Group] Sousou no Frieren S1 - 06.mkv", 1, 6)
}

func realTempDir(t *testing.T) string {
	t.Helper()
	dir, err := filepath.EvalSymlinks(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	return dir
}
