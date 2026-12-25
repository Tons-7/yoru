package store

import (
	"context"
	"testing"
)

func TestPinPlayingClearsOnlyItsEpisode(t *testing.T) {
	s := newTestStore(t)
	ctx := context.Background()
	seedAnime(t, s, 1)
	for _, r := range []struct{ hash, ep string }{{"old", "5"}, {"new", "5"}, {"other", "6"}} {
		if err := s.RecordTorrent(ctx, TorrentRecord{
			InfoHash: r.hash, EngineID: 1, Name: r.hash, AnimeID: 1, EpKey: r.ep, FilePath: r.hash + ".mkv", TotalSize: 100,
		}); err != nil {
			t.Fatal(err)
		}
	}
	for _, hash := range []string{"old", "other"} {
		if err := s.PinCache(ctx, hash, 0, true); err != nil {
			t.Fatal(err)
		}
	}
	pins := func() map[string]bool {
		entries, err := s.CacheEntries(ctx)
		if err != nil {
			t.Fatal(err)
		}
		out := map[string]bool{}
		for _, e := range entries {
			out[e.InfoHash] = e.Pinned
		}
		return out
	}

	if err := s.PinBeside(ctx, "new", 0); err != nil {
		t.Fatal(err)
	}
	if pinned := pins(); !pinned["old"] || !pinned["new"] {
		t.Errorf("pins = %v; want both releases of the episode kept", pinned)
	}
	if err := s.PinPlaying(ctx, 1, "5", "new", 0); err != nil {
		t.Fatal(err)
	}
	pinned := pins()
	if pinned["old"] || !pinned["new"] || !pinned["other"] {
		t.Errorf("pins = %v; want the replaced release cleared, the new one and the other episode's kept", pinned)
	}
}
