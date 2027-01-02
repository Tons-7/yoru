package server

import (
	"os"
	"path/filepath"
	"slices"
	"testing"

	"yoru/internal/config"
	"yoru/internal/deps"
)

func TestTheAppsOwnPartsAreFoundWhole(t *testing.T) {
	bin, outside := t.TempDir(), t.TempDir()
	t.Setenv("PATH", outside)
	h := newHarness(t, config.Config{BinDir: bin}, nil)
	put := func(dir string, names []string) {
		if err := os.MkdirAll(dir, 0o755); err != nil {
			t.Fatal(err)
		}
		for _, name := range names {
			if err := os.WriteFile(filepath.Join(dir, name), []byte("x"), 0o644); err != nil {
				t.Fatal(err)
			}
		}
	}
	versions := map[string]string{"player": "9.1", "motion": deps.FlyHighVersion}
	check := func(when string, player, system, motion bool) {
		t.Helper()
		parts := h.server.appParts(versions)
		if parts[0].Present != player || parts[0].System != system || parts[1].Present != motion {
			t.Errorf("%s: %+v", when, parts)
		}
	}
	check("nothing there", false, false, false)
	missing := func(when string, want ...string) {
		t.Helper()
		if got := h.server.missingParts(t.Context()); !slices.Equal(got, want) {
			t.Errorf("%s: gets %v, want %v", when, got, want)
		}
	}
	missing("smooth motion off")
	if err := h.store.SetSetting(t.Context(), "playback.smooth", "true"); err != nil {
		t.Fatal(err)
	}
	missing("smooth motion was on before the update", "motion")
	put(outside, deps.PlayerFiles[1:])
	check("one library missing", false, false, false)
	put(outside, deps.PlayerFiles)
	check("installed for the whole computer", true, true, false)
	put(bin, deps.PlayerFiles)
	put(filepath.Join(bin, deps.MotionDir), deps.MotionFiles)
	check("installed by Yoru", true, false, true)
	missing("everything there")
}
