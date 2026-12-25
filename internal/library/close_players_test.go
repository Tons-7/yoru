package library

import (
	"context"
	"os"
	"path/filepath"
	"sync"
	"testing"
	"time"

	"yoru/internal/anilist"
	"yoru/internal/player"
	"yoru/internal/store"
)

type closingPlayer struct {
	events chan player.Event
	once   sync.Once
}

func (c *closingPlayer) Play(context.Context, player.Options) error {
	c.events <- player.Event{Kind: player.EventPosition, Position: 60, Duration: 1400}
	return nil
}
func (c *closingPlayer) Events() <-chan player.Event { return c.events }
func (c *closingPlayer) Stop() {
	c.once.Do(func() {
		time.AfterFunc(100*time.Millisecond, func() {
			c.events <- player.Event{Kind: player.EventExit, Position: 300}
			close(c.events)
		})
	})
}

func TestClosingThePlayersSavesThePlace(t *testing.T) {
	ctx := context.Background()
	st := prefetchStore(t)
	episodes := 12
	st.ImportList(ctx, []store.Anime{{ID: 9, Romaji: "Show", Synonyms: "[]", Genres: "[]", Episodes: &episodes}}, nil, store.ImportMerge)
	path := filepath.Join(t.TempDir(), "Show - 01.mkv")
	if err := os.WriteFile(path, make([]byte, 1024), 0o644); err != nil {
		t.Fatal(err)
	}
	if _, err := st.SaveLocalFiles(ctx, 9, []store.LocalFile{{Path: path, Size: 1024, AnimeID: 9, Episode: 1, Season: 1, Confidence: 1}}); err != nil {
		t.Fatal(err)
	}
	vlc := &closingPlayer{events: make(chan player.Event, 2)}
	if err := st.SetSetting(ctx, "playback.player", "vlc"); err != nil {
		t.Fatal(err)
	}
	p := NewPlayback(st, nil, nil, &fakePlayer{}, t.TempDir(), discard()).WithPlayer("vlc", vlc).
		WithSync(NewSync(st, anilist.New(discard()), discard()))
	if _, err := p.Start(ctx, PlayRequest{AnimeID: 9, Episode: 1, Season: 1, External: true}); err != nil {
		t.Fatal(err)
	}

	p.ClosePlayers(5 * time.Second)

	if at, _ := st.ResumeAt(ctx, 9, "1"); at != 300 {
		t.Errorf("the place after closing is %v, want 300", at)
	}
}
