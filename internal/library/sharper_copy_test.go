package library

import (
	"context"
	"os"
	"path/filepath"
	"testing"

	"yoru/internal/store"
)

func TestASharperDownloadPlaysBeforeYourOwnFile(t *testing.T) {
	const (
		sharp = "[Best] Sousou no Frieren - 01 [1080p].mkv"
		small = "[Best] Sousou no Frieren - 01 [480p].mkv"
	)
	for name, c := range map[string]struct {
		own, download, audio, limit string
		unfinished, engineAway      bool
		plays                       string
	}{
		"your old file is smaller":        {own: "480p", download: sharp, plays: "torrent"},
		"your file is as sharp":           {own: "1080p", download: sharp, plays: "local"},
		"your file is sharper":            {own: "2160p", download: sharp, plays: "local"},
		"your file is the sharper of two": {own: "720p", download: small, plays: "local"},
		"your file says no size":          {own: "", download: sharp, plays: "local"},
		"the download isn't finished":     {own: "480p", download: sharp, unfinished: true, plays: "local"},
		"the download names another show": {own: "480p", download: "[Best] Bocchi the Rock - 01 [1080p].mkv", plays: "local"},
		"the download has no dub":         {own: "480p", download: sharp, audio: "dub", plays: "local"},
		"you want 720p at most":           {own: "720p", download: sharp, limit: "720p", plays: "local"},
		"the engine doesn't answer":       {own: "480p", download: sharp, engineAway: true, plays: "local"},
	} {
		t.Run(name, func(t *testing.T) {
			ctx := context.Background()
			engine := newFakeEngine()
			engine.finished[goodHash] = true
			p := newPlayback(t, engine, nil)
			if !c.engineAway {
				engine.ids[7] = goodHash
			}
			if err := p.store.RecordTorrent(ctx, store.TorrentRecord{InfoHash: goodHash, EngineID: 7, Name: c.download,
				AnimeID: 1, EpKey: "1", FilePath: c.download, TotalSize: 1 << 30}); err != nil {
				t.Fatal(err)
			}
			if err := p.store.SetCacheBytes(ctx, goodHash, 0, 1<<30, !c.unfinished); err != nil {
				t.Fatal(err)
			}
			own := filepath.Join(t.TempDir(), "Frieren - 01.mkv")
			if err := os.WriteFile(own, make([]byte, 1024), 0o644); err != nil {
				t.Fatal(err)
			}
			if _, err := p.store.SaveLocalFiles(ctx, 77, []store.LocalFile{
				{Path: own, Size: 1024, AnimeID: 1, Episode: 1, Season: 1, Resolution: c.own, Confidence: 1},
			}); err != nil {
				t.Fatal(err)
			}
			if c.engineAway {
				engine.dead[goodHash] = true
			}
			req := askFor(1)
			if c.audio != "" {
				req.Prefs.Audio = c.audio
			}
			if c.limit != "" {
				req.Prefs.Ladder = upTo(c.limit, req.Prefs.Ladder)
			}
			session, err := p.Start(ctx, req)
			if err != nil || session.Source != c.plays {
				t.Fatalf("session %+v, %v; want the %s copy", session, err, c.plays)
			}
			if _, starting := p.Stage(1, 1); starting {
				t.Error("the episode still counts as starting")
			}
		})
	}
}
