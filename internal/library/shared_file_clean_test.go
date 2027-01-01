package library

import (
	"os"
	"path/filepath"
	"testing"

	"yoru/internal/anilist"
	"yoru/internal/metadata"
	"yoru/internal/player"
	"yoru/internal/store"
)

func TestAutoDeleteWaitsForEveryEpisodeInAFile(t *testing.T) {
	c, st := newCache(t)
	ctx := t.Context()
	if err := st.SetSetting(ctx, "cache.autodelete", "now"); err != nil {
		t.Fatal(err)
	}
	if _, err := st.ImportList(ctx, []store.Anime{{ID: 7, Romaji: "Show", Synonyms: "[]", Genres: "[]"}}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	if _, err := st.SaveEpisodes(ctx, 7, []metadata.Episode{{Number: 1}, {Number: 2}, {Number: 3}}); err != nil {
		t.Fatal(err)
	}
	name := "Show - 01-02.mkv"
	if err := st.RecordTorrent(ctx, store.TorrentRecord{InfoHash: "pack", EngineID: 1, Name: name, AnimeID: 7, EpKey: "2",
		FilePath: name, TotalSize: 1 << 30}); err != nil {
		t.Fatal(err)
	}
	if err := st.SetCacheBytes(ctx, "pack", 0, 1<<30, true); err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(c.dir, name)
	if err := os.WriteFile(path, []byte("video"), 0o644); err != nil {
		t.Fatal(err)
	}

	for i, ep := range []int{1, 2} {
		if _, err := st.MarkWatched(ctx, 7, ep); err != nil {
			t.Fatal(err)
		}
		n, err := c.AutoDelete(ctx, 7)
		if err != nil || n != i || hashes(t, st)["pack"] == (i == 1) {
			t.Fatalf("after episode %d removed %d (err %v), still held: %v", ep, n, err, hashes(t, st)["pack"])
		}
		if i == 0 && !fileExists(path) {
			t.Fatal("the file is gone while episode 2 is unwatched")
		}
	}
}

func TestASharedVideoMovesTheListToItsLastEpisode(t *testing.T) {
	c, st := newCache(t)
	ctx := t.Context()
	if _, err := st.ImportList(ctx, []store.Anime{{ID: 7, Romaji: "Show", Synonyms: "[]", Genres: "[]"}}, nil, store.ImportMerge); err != nil {
		t.Fatal(err)
	}
	if _, err := st.SaveEpisodes(ctx, 7, []metadata.Episode{{Number: 1}, {Number: 2}, {Number: 3}}); err != nil {
		t.Fatal(err)
	}
	name := "Show - 01-02.mkv"
	if err := st.RecordTorrent(ctx, store.TorrentRecord{InfoHash: "pack", EngineID: 1, Name: name, AnimeID: 7, EpKey: "1",
		FilePath: name, TotalSize: 1 << 30}); err != nil {
		t.Fatal(err)
	}
	if err := st.SetCacheBytes(ctx, "pack", 0, 1<<30, true); err != nil {
		t.Fatal(err)
	}
	if err := st.SetSetting(ctx, "cache.autodelete", "now"); err != nil {
		t.Fatal(err)
	}
	p := NewPlayback(st, nil, nil, &fakePlayer{}, t.TempDir(), discard()).WithSync(NewSync(st, anilist.New(discard()), discard()))
	if _, err := st.SavePlayback(ctx, store.PlaybackState{AnimeID: 7, EpKey: "1", Position: 1500, Duration: 3000, Played: 1500, Catchup: true}); err != nil {
		t.Fatal(err)
	}
	if !p.save(7, 1, player.Event{Position: 2980, Duration: 3000}, 100, 0) {
		t.Fatal("the end of the video doesn't count as finished")
	}
	p.watched(7, 1)

	if entry, err := st.ListEntry(ctx, 7); err != nil || entry.Progress != 2 {
		t.Fatalf("the list says %+v %v, want episode 2", entry, err)
	}
	if n, err := c.AutoDelete(ctx, 7); err != nil || n != 1 {
		t.Fatalf("tidying removed %d (%v), want the finished video", n, err)
	}
}
