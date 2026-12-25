package engine

import (
	"io"
	"log/slog"
	"testing"
)

func TestWebSeedsStayOff(t *testing.T) {
	e, err := New(Options{CacheDir: t.TempDir(), SessionDir: t.TempDir()}, slog.New(slog.NewTextHandler(io.Discard, nil)))
	if err != nil {
		t.Fatal(err)
	}
	if !e.clientConfig(nil, 0).DisableWebseeds {
		t.Error("the engine plans web seed downloads every five seconds, and Yoru never has a web seed")
	}
}
