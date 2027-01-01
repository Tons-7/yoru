package update

import (
	"context"
	"errors"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"yoru/internal/config"
	"yoru/internal/install"
	"yoru/internal/store"
)

func waitForStage(t *testing.T, u *Updater, want Stage) Status {
	t.Helper()
	for end := time.Now().Add(10 * time.Second); ; time.Sleep(10 * time.Millisecond) {
		st := u.Status()
		if st.Stage == want {
			return st
		}
		if time.Now().After(end) {
			t.Fatalf("stage %s, want %s", st.Stage, want)
		}
	}
}

func TestOldUpdateNoticesAreReadOnceThatVersionRuns(t *testing.T) {
	st := testStore(t)
	ctx := context.Background()
	add := func(version string, updated bool) {
		payload := map[string]any{"version": version}
		if updated {
			payload["updated"] = true
		}
		if _, err := st.AddNotification(ctx, store.Notification{Kind: store.NotifyUpdate, Title: version, Payload: payload}); err != nil {
			t.Fatal(err)
		}
	}
	unread := func() (titles []string) {
		items, err := st.Notifications(ctx, true, 50)
		if err != nil {
			t.Fatal(err)
		}
		for _, n := range items {
			titles = append(titles, n.Title)
		}
		return titles
	}
	add("2026.08.27", false)
	add("2026.08.27", true)
	add("2026.08.30", false)
	if _, err := st.AddNotification(ctx, store.Notification{Kind: store.NotifyRelease, Title: "episode"}); err != nil {
		t.Fatal(err)
	}
	gh := fakeGitHub(t, "2026.08.31", []byte("new"), true)
	u := newUpdater(t, st, gh, filepath.Join(t.TempDir(), "yoru.exe"))

	setVersion(t, "dev")
	u.Serving(ctx)
	if got := unread(); len(got) != 4 {
		t.Fatalf("a dev build marked notices read, left %v", got)
	}
	setVersion(t, "2026.08.27")
	u.Serving(ctx)
	if got := strings.Join(unread(), ","); got != "episode,2026.08.30,2026.08.27" {
		t.Errorf("unread %q, want only the offer for the running version gone", got)
	}
	if _, err := u.Check(ctx); err != nil {
		t.Fatal(err)
	}
	if got := strings.Join(unread(), ","); got != "Yoru 2026.08.31 is available,episode,2026.08.27" {
		t.Errorf("unread %q, want the newest offer in place of the older one", got)
	}
}

func TestANewerReleaseClearsTheFailedOne(t *testing.T) {
	setVersion(t, "2026.08.24")
	st := testStore(t)
	exe := filepath.Join(t.TempDir(), "yoru.exe")
	if err := os.WriteFile(install.FailedMark(exe),[]byte("2026.08.27"), 0o644); err != nil {
		t.Fatal(err)
	}
	u := newUpdater(t, st, fakeGitHub(t, "2026.08.27", []byte("new"), true), exe)
	if got, err := u.Check(t.Context()); err != nil || !strings.Contains(got.Error, "2026.08.27") {
		t.Fatalf("status %+v, %v; want it to name the version that failed", got, err)
	}
	next := fakeGitHub(t, "2026.08.30", []byte("new"), true)
	u.api, u.web = next.URL, next.URL
	if got, err := u.Check(t.Context()); err != nil || got.Error != "" || !got.Available {
		t.Fatalf("status %+v, %v; the older failure is still shown for a new version", got, err)
	}
}

func TestNothingIsDownloadedWhenTheProgramCannotBeReplaced(t *testing.T) {
	setVersion(t, "2026.08.24")
	gh := fakeGitHub(t, "2026.08.27", []byte("new"), true)
	downloads := 0
	counted := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if strings.HasSuffix(r.URL.Path, ".zip") {
			downloads++
		}
		gh.Config.Handler.ServeHTTP(w, r)
	}))
	defer counted.Close()
	u := newUpdater(t, testStore(t), counted, filepath.Join(t.TempDir(), "gone", "yoru.exe"))
	if _, err := u.Check(t.Context()); err != nil {
		t.Fatal(err)
	}
	err := u.Prepare()
	if err == nil || !strings.Contains(err.Error(), "by hand") {
		t.Fatalf("prepare: %v, want it to say how to update by hand", err)
	}
	if got := u.Status(); got.Stage != StageFailed || got.Error != err.Error() || downloads != 0 {
		t.Errorf("status %+v after %d downloads", got, downloads)
	}
}

func TestAFailedUpdateIsSaidInPlainWords(t *testing.T) {
	setVersion(t, "2026.08.24")
	gh := fakeGitHub(t, "2026.08.27", []byte("new binary"), true)
	exe := filepath.Join(t.TempDir(), config.ExeName("yoru"))
	os.WriteFile(exe, []byte("old binary"), 0o755)
	u := newUpdater(t, testStore(t), gh, exe)
	u.launch = func(string) error { return errors.New("fork/exec: access is denied") }
	if _, err := u.Check(t.Context()); err != nil {
		t.Fatal(err)
	}
	if err := u.Prepare(); err != nil {
		t.Fatal(err)
	}
	waitForStage(t, u, StageReady)
	err := u.Install()
	const want = "Yoru 2026.08.27 didn't start, so this version is back."
	if got := u.Status(); err == nil || err.Error() != want || got.Error != want {
		t.Errorf("install says %v, status says %q", err, got.Error)
	}

	broken := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if strings.HasSuffix(r.URL.Path, ".zip") {
			http.Error(w, "gone", http.StatusBadGateway)
			return
		}
		gh.Config.Handler.ServeHTTP(w, r)
	}))
	defer broken.Close()
	u = newUpdater(t, testStore(t), gh, exe)
	if _, err := u.Check(t.Context()); err != nil {
		t.Fatal(err)
	}
	u.mu.Lock()
	u.status.Latest.URL = broken.URL + "/" + AssetName("2026.08.27")
	u.mu.Unlock()
	if err := u.Prepare(); err != nil {
		t.Fatal(err)
	}
	if got := waitForStage(t, u, StageFailed); !strings.HasPrefix(got.Error, "The update couldn't be downloaded.") {
		t.Errorf("a failed download says %q", got.Error)
	}
}
