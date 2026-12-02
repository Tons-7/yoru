package server

import (
	"slices"
	"testing"

	"yoru/internal/deps"
)

func TestOnlyToolsOnAnOldPinAreFetchedAgain(t *testing.T) {
	for _, c := range []struct {
		installed map[string]string
		want      []string
	}{
		{nil, nil},
		{map[string]string{"flyhigh": deps.FlyHighVersion, "cloudflared": deps.CloudflaredVersion, "mpv": "1"}, nil},
		{map[string]string{"cloudflared": "2020.1.1", "ffmpeg": "8"}, []string{"cloudflared"}},
		{map[string]string{"cloudflared": "2020.1.1", "flyhigh": "0.1"}, []string{"cloudflared", "flyhigh"}},
	} {
		got := offPin(c.installed)
		slices.Sort(got)
		if !slices.Equal(got, c.want) {
			t.Errorf("with %v: %v, want %v", c.installed, got, c.want)
		}
	}
}
