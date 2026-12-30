package transcode

import (
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func watchSession(t *testing.T, m *Manager, id, source string, info *MediaInfo) *Session {
	t.Helper()
	s, err := m.Watch(id, source, info)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { m.Close(s.ID) })
	return s
}

func TestEveryWatcherHasItsOwnSessionAndConvertsNothing(t *testing.T) {
	m := quietManager(t)
	first := watchSession(t, m, "1-2", "a.mkv", &MediaInfo{})
	second := watchSession(t, m, "1-2", "a.mkv", &MediaInfo{})
	if first.ID == second.ID || BaseID(first.ID) != "1-2" || !strings.HasPrefix(first.ID, "1-2-watch-") {
		t.Fatalf("names %s and %s", first.ID, second.ID)
	}
	if !sessionFolder.MatchString(filepath.Base(first.Dir())) {
		t.Errorf("a folder left behind by a crash would stay: %s", first.Dir())
	}
	if err := first.Prestart(0); !errors.Is(err, errOriginal) {
		t.Errorf("prestart: %v", err)
	}
	if err := first.WaitSegment(t.Context(), 0, time.Second); !errors.Is(err, errOriginal) {
		t.Errorf("a segment: %v", err)
	}
	if m.Converting() || len(m.Sources()) != 2 {
		t.Errorf("converting %v, sources %v", m.Converting(), m.Sources())
	}
	if !m.Close(first.ID) {
		t.Fatal("the first watcher could not leave")
	}
	if _, err := os.Stat(first.Dir()); err == nil {
		t.Error("the folder of a watcher who left is still there")
	}
	if s, ok := m.Episode("1-2"); !ok || s != second {
		t.Error("the second watcher went with the first")
	}
}

func TestAWatcherChangesNothingForThePage(t *testing.T) {
	m := quietManager(t)
	dir := t.TempDir()
	file := filepath.Join(dir, "a.mkv")
	if err := os.WriteFile(file, []byte("one"), 0o644); err != nil {
		t.Fatal(err)
	}
	native := watchSession(t, m, "1-2", file, &MediaInfo{Duration: 1400})
	stamp := stampOf(file)
	if s := m.sibling("1-2", file, stamp); s != nil {
		t.Errorf("a page's stream copies what %s knows", s.ID)
	}
	if name, s := m.nameFor("1-2", file, stamp); name != "1-2" || s != nil {
		t.Errorf("a page's stream is named %s", name)
	}
	if err := os.WriteFile(file, []byte("longer"), 0o644); err != nil {
		t.Fatal(err)
	}
	if gone := m.changedFiles("1-2", file, stampOf(file)); len(gone) != 0 {
		t.Errorf("a page's stream closes %v", gone)
	}
	if s, ok := m.EpisodeOf("1-2", 1400); !ok || s != native {
		t.Error("the watcher is not found by its length")
	}
	page := seatedSession(t, m, "1-2-dev1", file)
	page.Info = &MediaInfo{Duration: 1400}
	for range 20 {
		if s, _ := m.Episode("1-2"); s != page {
			t.Fatal("the watcher comes before the page")
		}
		if s, _ := m.EpisodeOf("1-2", 1400); s != page {
			t.Fatal("the watcher comes before the page of the same length")
		}
		if s, ok := m.EpisodeOf("1-2", 900); !ok || s != page {
			t.Fatal("a watcher made the page's stream uncertain")
		}
	}
	page.Info = &MediaInfo{Duration: 1200}
	if s, _ := m.EpisodeOf("1-2", 1400); s != native {
		t.Error("the release of another length is taken for the watcher's")
	}
}

func TestAWatcherWhoGoesQuietIsLetGo(t *testing.T) {
	was := reapEvery
	reapEvery = 10 * time.Millisecond
	t.Cleanup(func() { reapEvery = was })
	m := quietManager(t)
	idle := make(chan string, 4)
	m.OnIdle(func(id string) { idle <- id })
	quiet := watchSession(t, m, "1-1", "a.mkv", &MediaInfo{})
	beating := watchSession(t, m, "2-1", "b.mkv", &MediaInfo{})
	for _, s := range []*Session{quiet, beating} {
		s.mu.Lock()
		s.touched = time.Now().Add(-WatchIdle - time.Second)
		s.mu.Unlock()
	}
	m.Get(beating.ID)
	go m.Reap(t.Context())
	select {
	case id := <-idle:
		if id != quiet.ID {
			t.Fatalf("%s was let go", id)
		}
	case <-time.After(5 * time.Second):
		t.Fatal("the quiet watcher was never let go")
	}
	if _, ok := m.Peek(beating.ID); !ok {
		t.Error("a watcher who still answers was let go")
	}
}

func TestAWatcherSaysWhatItPlays(t *testing.T) {
	m := quietManager(t)
	page := seatedSession(t, m, "1-1", "a.mkv")
	if m.Describe(page.ID, &MediaInfo{Duration: 9}) || page.Info.Duration != 0 {
		t.Error("a page's stream took a watcher's word")
	}
	s := watchSession(t, m, "1-1", "a.mkv", &MediaInfo{})
	if !m.Describe(s.ID, &MediaInfo{Duration: 1400}) {
		t.Fatal("the watcher is not known")
	}
	now, ok := m.Peek(s.ID)
	if !ok || now.Info.Duration != 1400 || now.Dir() != s.Dir() || now.Source != "a.mkv" || s.Info.Duration != 0 {
		t.Errorf("described as %+v", now)
	}
	if !m.Close(s.ID) || m.Describe(s.ID, &MediaInfo{Duration: 1}) {
		t.Error("a watcher who left is still described")
	}
}

func TestChaptersAreKnownByTheirNames(t *testing.T) {
	got := KnownChapters([]Chapter{
		{Title: "Intro", Start: 0, End: 90, Kind: "ed"}, {Title: "Part A", Start: 90, End: 700},
		{Title: "Ending", Start: 1300, End: 1390}, {Title: "Opening", Start: 5, End: 5},
		{Title: "Preview", Start: 1390, End: 1391},
	})
	kinds := ""
	for _, c := range got {
		kinds += c.Kind + ","
	}
	if kinds != "op,,ed,," {
		t.Errorf("kinds %q", kinds)
	}
}
