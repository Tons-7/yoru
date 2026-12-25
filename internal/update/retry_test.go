package update

import (
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"yoru/internal/config"
)

func TestSavedNotesSurviveAReleaseListThatFails(t *testing.T) {
	setVersion(t, "2026.08.27")
	st := testStore(t)
	saved, _ := json.Marshal([]Notes{{Version: "2026.08.27", Notes: "newest"}, {Version: "2026.08.25", Notes: "skipped"}})
	for key, value := range map[string]string{notesKey: string(saved), "update.version": "2026.08.24"} {
		if err := st.SetSetting(t.Context(), key, value); err != nil {
			t.Fatal(err)
		}
	}
	u := newUpdater(t, st, fakeGitHub(t, "2026.08.30", []byte("new"), true), filepath.Join(t.TempDir(), "yoru.exe"))
	u.Started(t.Context())
	got, err := u.Check(t.Context())
	if err != nil {
		t.Fatal(err)
	}
	if len(got.WhatsNew) != 2 || got.WhatsNew[1].Notes != "skipped" {
		t.Errorf("what's new %+v, want the notes saved before the restart kept", got.WhatsNew)
	}
	if len(got.Pending) != 1 || got.Pending[0].Notes != "notes" {
		t.Errorf("pending %+v", got.Pending)
	}
}

func TestANewerVersionReplacesAFailedDownload(t *testing.T) {
	setVersion(t, "2026.08.24")
	first := fakeGitHub(t, "2026.08.27", []byte("27"), true)
	exe := filepath.Join(t.TempDir(), config.ExeName("yoru"))
	os.WriteFile(exe, []byte("old"), 0o755)
	u := newUpdater(t, testStore(t), first, exe)
	if _, err := u.Check(t.Context()); err != nil {
		t.Fatal(err)
	}
	u.set(func(s *Status) { s.Stage, s.Error = StageFailed, "The download stopped." })
	if got, _ := u.Check(t.Context()); got.Stage != StageFailed || got.Error == "" {
		t.Errorf("the same version: %+v, want its failure kept", got)
	}
	next := fakeGitHub(t, "2026.08.30", []byte("30"), true)
	u.api, u.web = next.URL, next.URL
	if got, _ := u.Check(t.Context()); got.Stage != StageIdle || got.Error != "" || !got.Available {
		t.Errorf("%+v, want the newer version offered without the old error", got)
	}
}

func TestTryAgainUsesTheDownloadThatIsAlreadyThere(t *testing.T) {
	setVersion(t, "2026.08.24")
	gh := fakeGitHub(t, "2026.08.27", []byte("new binary"), true)
	var downloads atomic.Int32
	counted := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		downloads.Add(1)
		gh.Config.Handler.ServeHTTP(w, r)
	}))
	defer counted.Close()
	exe := filepath.Join(t.TempDir(), config.ExeName("yoru"))
	os.WriteFile(exe, []byte("old binary"), 0o755)
	u := newUpdater(t, testStore(t), gh, exe)
	u.launch = func(string) error { return errors.New("held by a scanner") }
	if _, err := u.Check(t.Context()); err != nil {
		t.Fatal(err)
	}
	u.mu.Lock()
	u.status.Latest.URL = counted.URL + "/dl/" + AssetName("2026.08.27")
	u.mu.Unlock()
	if err := u.Prepare(); err != nil {
		t.Fatal(err)
	}
	waitForStage(t, u, StageReady)
	if u.Install() == nil {
		t.Fatal("installed without starting")
	}
	if err := u.Prepare(); err != nil {
		t.Fatal(err)
	}
	waitForStage(t, u, StageReady)
	if n := downloads.Load(); n != 1 {
		t.Errorf("downloaded %d times, want once", n)
	}
}

func TestASilentChecksumFileDoesNotHoldTheUpdate(t *testing.T) {
	was := smallFileLimit
	smallFileLimit = 100 * time.Millisecond
	t.Cleanup(func() { smallFileLimit = was })
	setVersion(t, "2026.08.24")
	gh := fakeGitHub(t, "2026.08.27", []byte("new binary"), true)
	silent := httptest.NewServer(http.HandlerFunc(func(_ http.ResponseWriter, r *http.Request) { <-r.Context().Done() }))
	defer silent.Close()
	defer silent.CloseClientConnections()
	exe := filepath.Join(t.TempDir(), config.ExeName("yoru"))
	os.WriteFile(exe, []byte("old binary"), 0o755)
	u := newUpdater(t, testStore(t), gh, exe)
	if _, err := u.Check(t.Context()); err != nil {
		t.Fatal(err)
	}
	u.mu.Lock()
	u.status.Latest.Sums = silent.URL
	u.mu.Unlock()
	if err := u.Prepare(); err != nil {
		t.Fatal(err)
	}
	if got := waitForStage(t, u, StageFailed); !strings.HasPrefix(got.Error, "The update couldn't be downloaded.") {
		t.Errorf("error %q", got.Error)
	}
}

func TestUnfinishedStartsAreCountedUntilOneServes(t *testing.T) {
	exe := filepath.Join(t.TempDir(), "yoru.exe")
	if n := UnfinishedStarts(exe); n != 0 {
		t.Fatalf("%d before any start", n)
	}
	NoteStarts(exe, 1)
	NoteStarts(exe, 2)
	if n := UnfinishedStarts(exe); n != 2 {
		t.Fatalf("%d after two starts", n)
	}
	was := Version
	Version = was + ".1"
	other := UnfinishedStarts(exe)
	Version = was
	if other != 0 {
		t.Fatalf("another version is judged by %d starts that weren't its own", other)
	}
	Cleanup(exe)
	if n := UnfinishedStarts(exe); n != 0 {
		t.Fatalf("%d after a start that served", n)
	}
}
