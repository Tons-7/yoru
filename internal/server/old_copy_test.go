package server

import (
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

	"yoru/internal/config"
	"yoru/internal/library"
	"yoru/internal/store"
	"yoru/internal/torrent"
	"yoru/internal/transcode"
)

func TestAnOldCopyBeingWatchedStaysTheOneInUse(t *testing.T) {
	engine := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		io.WriteString(w, `{"torrents":[]}`)
	}))
	t.Cleanup(engine.Close)
	h := newHarness(t, config.Config{}, nil, func(d *Deps) {
		log := slog.New(slog.NewTextHandler(io.Discard, nil))
		d.Playback = library.NewPlayback(d.Store, nil, torrent.NewClient(engine.URL), nil, t.TempDir(), log)
	})
	ctx := t.Context()
	old, replacement := strings.Repeat("a", 40), strings.Repeat("b", 40)
	record := func(hash string, engineID int) {
		t.Helper()
		if err := h.store.RecordTorrent(ctx, store.TorrentRecord{InfoHash: hash, EngineID: engineID, Name: hash, AnimeID: 1,
			EpKey: "5", FileIndex: 0, FilePath: hash + ".mkv", TotalSize: 100}); err != nil {
			t.Fatal(err)
		}
	}
	record(old, 1)
	if err := h.store.SetCacheBytes(ctx, old, 0, 100, true); err != nil {
		t.Fatal(err)
	}
	if err := h.store.PinPlaying(ctx, 1, "5", old, 0); err != nil {
		t.Fatal(err)
	}
	record(replacement, 2)

	session := &transcode.Session{ID: sessionID(1, 5), Source: engine.URL + "/torrents/1/stream/0"}
	if rec, found, err := h.server.torrentBehind(ctx, 1, 5, session.Source); err != nil || !found || rec.InfoHash != old {
		t.Fatalf("the stream reads %+v (found %v, err %v), want the old copy", rec, found, err)
	}
	if !h.server.sourceComplete(ctx, session) {
		t.Error("the finished copy being watched counts as still arriving")
	}
	if rec, _, _ := h.server.torrentBehind(ctx, 1, 5, engine.URL+"/torrents/9/stream/0"); rec.InfoHash != replacement {
		t.Errorf("an unknown address gave %s, want the chosen release", rec.InfoHash)
	}

	h.server.SessionIdle(sessionID(1, 5))
	entries, err := h.store.CacheEntries(ctx)
	if err != nil {
		t.Fatal(err)
	}
	for _, e := range entries {
		if e.Pinned {
			t.Errorf("%s still counts as playing after the episode was left", e.InfoHash)
		}
	}
}
