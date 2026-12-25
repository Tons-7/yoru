package player

import (
	"strings"
	"testing"
)

func TestAudioLanguagesForMpv(t *testing.T) {
	if !strings.Contains(AudioLanguages("dub"), "eng") {
		t.Error("dub should prefer english")
	}
	if !strings.Contains(AudioLanguages("sub"), "jpn") {
		t.Error("sub should prefer japanese")
	}
	for _, pref := range []string{"either", ""} {
		if AudioLanguages(pref) != "" {
			t.Errorf("%q should impose no language", pref)
		}
	}
}

func TestSubtitleLanguagesForMpv(t *testing.T) {
	if got := SubtitleLanguages([]string{"en", "pt"}); got != "en,eng,english,pt,por,portuguese,pt-br" {
		t.Errorf("slang = %q", got)
	}
	if got := SubtitleLanguages([]string{"xx"}); got != "xx" {
		t.Errorf("an unknown code should pass through, got %q", got)
	}
	if got := SubtitleLanguages(nil); got != "" {
		t.Errorf("no languages should impose none, got %q", got)
	}
}

func TestSubtitleLookFollowsTheMpv(t *testing.T) {
	newer := func(o string) bool { return o == "sub-outline-color" || o == "sub-border-style" }
	older := func(o string) bool { return false }
	if got := strings.Join(SubtitleLookArgs("yellow", false, newer), " "); !strings.Contains(got, "--sub-outline-color=#000000") || strings.Contains(got, "border") {
		t.Errorf("newer mpv: %s", got)
	}
	if got := strings.Join(SubtitleLookArgs("box", false, older), " "); !strings.Contains(got, "--sub-border-size=3") || strings.Contains(got, "background-box") {
		t.Errorf("older mpv, box asked: %s", got)
	}
	if got := strings.Join(SubtitleLookArgs("yellow-box", true, newer), " "); !strings.Contains(got, "#FFFF00") ||
		!strings.Contains(got, "background-box") || !strings.Contains(got, "--sub-pos=92") ||
		!strings.Contains(got, "--sub-ass-override=force") {
		t.Errorf("yellow on a box, raised: %s", got)
	}
	if got := SubtitleLookArgs("", false, newer); got != nil {
		t.Errorf("as made: %v", got)
	}
	if got := SubtitleLookArgs("", true, newer); len(got) != 1 || got[0] != "--sub-pos=92" {
		t.Errorf("only raised: %v, want the release's own look kept", got)
	}
}
