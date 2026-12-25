package config

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func TestTheWindowThatTookTheLinkIsRaised(t *testing.T) {
	before := []shellWindow{{1, "Mail"}, {2, "News"}}
	for name, c := range map[string]struct {
		now  []shellWindow
		try  int
		want uintptr
	}{
		"a new window":                 {[]shellWindow{{1, "Mail"}, {3, "AniList"}, {2, "News"}}, 0, 3},
		"a new window beside a clock":  {[]shellWindow{{1, "Mail (1)"}, {2, "News 0:04"}, {3, "AniList"}}, 9, 3},
		"a new tab in front":           {[]shellWindow{{1, "AniList"}, {2, "News"}}, 0, 1},
		"another title moves too":      {[]shellWindow{{2, "News 0:04"}, {1, "AniList"}}, 9, 1},
		"a title behind, too early":    {[]shellWindow{{1, "Mail"}, {2, "News 0:04"}}, 1, 0},
		"a new tab in the back window": {[]shellWindow{{1, "Mail"}, {2, "AniList"}}, 5, 2},
		"nothing yet":                  {before, 1, 0},
		"nothing told them apart":      {before, 20, 1},
		"the browser has no window":    {nil, 20, 0},
	} {
		if got := showsTheLink(before, c.now, c.try); got != c.want {
			t.Errorf("%s: window %d, want %d", name, got, c.want)
		}
	}
}

func TestTheDefaultBrowserIsKnown(t *testing.T) {
	if os.Getenv("CI") != "" {
		t.Skip("a build machine may have no default browser")
	}
	browser := defaultBrowser()
	if browser == "" {
		t.Skip("no default browser on this machine")
	}
	if !strings.EqualFold(filepath.Ext(browser), ".exe") {
		t.Errorf("the default browser is %q, want a program", browser)
	}
}

func TestAWindowsProgramIsNamed(t *testing.T) {
	self, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	if got := programOf(uint32(os.Getpid())); !strings.EqualFold(got, filepath.Base(self)) {
		t.Errorf("this program is %q, want %q", got, filepath.Base(self))
	}
}

func TestALinkOpensInFront(t *testing.T) {
	if os.Getenv("YORU_LIVE_WINDOWS") == "" {
		t.Skip("opens a real browser tab; set YORU_LIVE_WINDOWS=1")
	}
	browser := defaultBrowser()
	if err := OpenLink("https://anilist.co/anime/1"); err != nil {
		t.Fatal(err)
	}
	for range 60 {
		time.Sleep(100 * time.Millisecond)
		front, _, _ := getForegroundWindow.Call()
		for _, w := range browserWindows(browser, 0) {
			if w.hwnd == front {
				return
			}
		}
	}
	t.Fatalf("%s opened the link behind the window in front", browser)
}
