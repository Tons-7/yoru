package main

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"runtime/debug"
	"strconv"
	"strings"
	"testing"
	"testing/synctest"
	"time"

	"yoru/internal/config"
	"yoru/internal/db"
	"yoru/internal/install"
	"yoru/internal/proc"
	"yoru/internal/store"
	"yoru/internal/torrent"
	"yoru/internal/update"
)

func quiet() *slog.Logger { return slog.New(slog.NewTextHandler(io.Discard, nil)) }

func asVersion(t *testing.T, version string) {
	was := update.Version
	update.Version = version
	t.Cleanup(func() { update.Version = was })
}

func updated(t *testing.T, starts int) (exe string) {
	t.Helper()
	exe = filepath.Join(t.TempDir(), "yoru.exe")
	for path, body := range map[string]string{exe: "new", exe + ".old": "old"} {
		if err := os.WriteFile(path, []byte(body), 0o755); err != nil {
			t.Fatal(err)
		}
	}
	update.NoteStarts(exe, starts)
	return exe
}

func full(t *testing.T) error {
	t.Helper()
	conn, err := sql.Open("sqlite", filepath.Join(t.TempDir(), "small.db")+"?_pragma=max_page_count(2)")
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	if _, err = conn.Exec(`CREATE TABLE a (b BLOB); INSERT INTO a VALUES (zeroblob(100000))`); err == nil {
		t.Fatal("the small database took more than it holds")
	}
	return fmt.Errorf("copy the database before updating it: %w", err)
}

func TestAVersionThatNeverServesIsPutBack(t *testing.T) {
	broken := errors.New("broken")
	for name, tc := range map[string]struct {
		handover, unclaimed, serving, stopped bool
		starts                                int
		err                                   error
		back, remembered                      bool
		words                                 string
		left                                  int
	}{
		"it fails right after the update":       {handover: true, err: broken, back: true, remembered: true},
		"it fails when started by hand again":   {starts: 1, err: broken, back: true, remembered: true},
		"it never got as far as the lock":       {handover: true, unclaimed: true, err: broken, words: "broken"},
		"it serves":                             {handover: true, serving: true, left: 1},
		"a stop is asked for":                   {handover: true, stopped: true, err: context.Canceled, left: 1},
		"a stop is asked for at the second try": {starts: 1, stopped: true, err: http.ErrServerClosed, left: 1},
		"no update is being tried":              {err: broken, words: "broken"},
		"the drive is full":                     {handover: true, err: full(t), back: true, words: "full"},
		"the data folder can't be written":      {handover: true, err: fs.ErrPermission, back: true, words: "data folder"},
	} {
		t.Run(name, func(t *testing.T) {
			exe := updated(t, tc.starts)
			started := 0
			a := newAttempt(exe, tc.handover, quiet())
			a.relaunch = func(path string) error {
				if started++; path != exe {
					t.Errorf("started %s", path)
				}
				return nil
			}
			if !tc.unclaimed {
				if err := a.claim(); err != nil {
					t.Fatal(err)
				}
			}
			a.serving = tc.serving
			got := a.ended(tc.stopped, tc.err)

			body, _ := os.ReadFile(exe)
			if back := string(body) == "old"; back != tc.back || (started == 1) != tc.back {
				t.Errorf("put back = %v, started %d times; want %v", back, started, tc.back)
			}
			if _, err := os.Stat(exe + ".failed-version"); (err == nil) != tc.remembered {
				t.Errorf("marked as a bad version = %v, want %v", err == nil, tc.remembered)
			}
			if n := update.UnfinishedStarts(exe); n != tc.left {
				t.Errorf("%d starts noted, want %d", n, tc.left)
			}
			_, silent := errors.AsType[steppedBack](got)
			switch {
			case tc.words != "":
				if got == nil || silent || !strings.Contains(got.Error(), tc.words) {
					t.Errorf("told %v, want words about %q", got, tc.words)
				}
			case tc.back:
				if !silent {
					t.Errorf("a box about %v would hide the version that is back", got)
				}
			case got != nil:
				t.Errorf("told %v, want nothing", got)
			}
		})
	}
}

func TestAVersionThatDiedTwiceIsPutBackAtOnce(t *testing.T) {
	exe := updated(t, 0)
	for n := range 2 {
		if err := newAttempt(exe, n == 0, quiet()).claim(); err != nil {
			t.Fatalf("start %d: %v", n+1, err)
		}
	}
	a := newAttempt(exe, false, quiet())
	a.relaunch = func(string) error { return nil }
	err := a.claim()
	if !errors.Is(err, errNeverServed) {
		t.Fatalf("the third start: %v", err)
	}
	a.ended(false, err)
	if body, _ := os.ReadFile(exe); string(body) != "old" {
		t.Error("the previous version is not back")
	}
}

func TestAPreviousVersionThatWillNotStartIsNotHidden(t *testing.T) {
	a := newAttempt(updated(t, 0), true, quiet())
	a.relaunch = func(string) error { return errors.New("no") }
	if err := a.claim(); err != nil {
		t.Fatal(err)
	}
	broken := errors.New("broken")
	if err := a.ended(false, broken); err != broken {
		t.Errorf("told %v, want the reason", err)
	}
}

func TestTheDataFolderIsNamedWhenItCannotBeUsed(t *testing.T) {
	path := t.TempDir()
	unlock, err := lockSoon(t.Context(), path, 300*time.Millisecond)
	if unlock != nil || err == nil || errors.Is(err, proc.ErrHeld) {
		t.Fatalf("a lock that can't be opened: %v, %v", unlock != nil, err)
	}
	said := cannotUse(path, err)
	if !strings.Contains(said.Error(), path) || strings.Contains(said.Error(), "already running") || !errors.Is(said, err) {
		t.Errorf("told %q", said)
	}
	held, err := proc.Lock(filepath.Join(path, "yoru.lock"))
	if err != nil {
		t.Fatal(err)
	}
	defer held()
	started := time.Now()
	if _, err := lockSoon(t.Context(), filepath.Join(path, "yoru.lock"), time.Minute); !errors.Is(err, proc.ErrHeld) || time.Since(started) > 10*time.Second {
		t.Errorf("held by a running Yoru: %v after %v", err, time.Since(started))
	}
}

func TestTheMarkOfARunningServerIsNotLeftByOneThatIsLeaving(t *testing.T) {
	path := filepath.Join(t.TempDir(), "yoru.running")
	there := func() string {
		text, _ := os.ReadFile(path)
		return string(text)
	}
	ctx, cancel := context.WithCancel(t.Context())
	for _, system := range []string{"windows", "android"} {
		if err := noteRunning(ctx, system, path); err != nil || there() != "" {
			t.Errorf("%s left %q, %v", system, there(), err)
		}
	}
	for _, system := range []string{"linux", "darwin"} {
		if err := noteRunning(ctx, system, path); err != nil || there() != strconv.Itoa(os.Getpid()) {
			t.Errorf("%s noted %q, %v", system, there(), err)
		}
	}
	cancel()
	if err := noteRunning(ctx, "linux", path); err != nil || there() != "" {
		t.Errorf("a leaving server left %q, %v", there(), err)
	}
}

func TestADriveWithoutLocksStillStarts(t *testing.T) {
	was := lockFile
	t.Cleanup(func() { lockFile = was })
	dir := t.TempDir()

	lockFile = func(string) (func(), error) { return nil, errors.New("not supported") }
	unlock, err := lockCache(dir, time.Minute, quiet())
	if err != nil || unlock == nil {
		t.Fatalf("a drive that can't lock: %v", err)
	}
	unlock()

	lockFile = was
	held, err := proc.Lock(filepath.Join(dir, torrent.CacheLockName))
	if err != nil {
		t.Fatal(err)
	}
	defer held()
	if _, err := lockCache(dir, 0, quiet()); err == nil || !strings.Contains(err.Error(), "another Yoru") {
		t.Errorf("held by another Yoru: %v", err)
	}
}

func TestANewerCopySaysTheOlderOneIsRunning(t *testing.T) {
	version := "2026.12.14"
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		fmt.Fprintf(w, `{"version":%q}`, version)
	}))
	defer srv.Close()
	asVersion(t, "2026.12.21")
	err := olderRunning(yoruAnswers(srv.URL))
	if err == nil || !strings.Contains(err.Error(), "2026.12.14") || !strings.Contains(err.Error(), "2026.12.21") {
		t.Errorf("an older one runs: %v", err)
	}
	for _, version = range []string{"2026.12.21", "2026.12.28", "dev", ""} {
		if err := olderRunning(yoruAnswers(srv.URL)); err != nil {
			t.Errorf("running %q: %v", version, err)
		}
	}
}

func TestAnotherYoruOnTheAddressIsNamed(t *testing.T) {
	msg := takenByAnother(config.Config{Addr: "127.0.0.1:4321"}).Error()
	if !strings.Contains(msg, "127.0.0.1:4321") || !strings.Contains(msg, "Another Yoru") || !strings.Contains(msg, "config.toml") {
		t.Errorf("message = %q", msg)
	}
}

func TestOneOwnAddressIsNoticed(t *testing.T) {
	for addr, want := range map[string]bool{
		"192.168.1.20:4321": true, "[fd00::5]:4321": true,
		"127.0.0.1:4321": false, "0.0.0.0:4321": false, "[::]:4321": false, "[::1]:4321": false, "localhost:4321": false, ":4321": false, "x": false,
	} {
		if got := oneAddressOnly(addr); got != want {
			t.Errorf("%s: %v", addr, got)
		}
	}
}

func TestAHalfFilledCertificateIsNamed(t *testing.T) {
	for want, cfg := range map[string]config.Config{
		"no tls_key":  {TLSCert: "a.pem"},
		"no tls_cert": {TLSKey: "a.key"},
	} {
		if got := tlsProblem(cfg); !strings.Contains(got, want) {
			t.Errorf("%q, want %q in it", got, want)
		}
	}
	if got := tlsProblem(config.Config{}) + tlsProblem(config.Config{TLSCert: "a", TLSKey: "b"}); got != "" {
		t.Errorf("nothing is wrong, but %q", got)
	}
}

func TestAQuietStartWaitsForTheTrayIcon(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		from := time.Now()
		if !iconAppears(t.Context(), func() bool { return time.Since(from) > 12*time.Second }, 35*time.Second) {
			t.Error("the icon came after 12 s and the window opened anyway")
		}
		from = time.Now()
		if iconAppears(t.Context(), func() bool { return false }, 35*time.Second) || time.Since(from) < 30*time.Second {
			t.Errorf("no icon at all: gave up after %v", time.Since(from))
		}
	})
}

func TestTheFirstReleaseCheckWaitsForTheLists(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		var ready firstRuns
		pull := ready.of(func(context.Context) error { time.Sleep(4 * time.Second); return errors.New("offline") })
		airing := ready.of(func(context.Context) error { time.Sleep(9 * time.Second); return nil })
		go pull(t.Context())
		go airing(t.Context())
		from := time.Now()
		ready.wait(t.Context(), 30*time.Second)
		if took := time.Since(from); took != 9*time.Second {
			t.Errorf("waited %v, want 9s", took)
		}
		pull(t.Context())
		from = time.Now()
		ready.wait(t.Context(), 30*time.Second)
		if time.Since(from) != 0 {
			t.Error("later checks wait too")
		}

		var slow firstRuns
		run := slow.of(func(context.Context) error { time.Sleep(time.Hour); return nil })
		go run(t.Context())
		from = time.Now()
		slow.wait(t.Context(), 30*time.Second)
		if took := time.Since(from); took != 30*time.Second {
			t.Errorf("a list that hangs held the check for %v", took)
		}
		time.Sleep(time.Hour)
	})
}

func openStore(t *testing.T) *store.Store {
	t.Helper()
	conn, err := db.Open(filepath.Join(t.TempDir(), "yoru.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { conn.Close() })
	if err := conn.Migrate(); err != nil {
		t.Fatal(err)
	}
	return store.New(conn)
}

func TestAFailedFirstMALImportIsTriedAgain(t *testing.T) {
	st, ctx := openStore(t), t.Context()
	if err := st.SetSetting(ctx, "sync.auto", "false"); err != nil {
		t.Fatal(err)
	}
	if syncPulls(ctx, st) {
		t.Fatal("checking the list is still on")
	}
	if !malPullDue(ctx, st) {
		t.Error("the first import never came through and is not tried again")
	}
	if err := st.Pulled(ctx, "mal"); err != nil {
		t.Fatal(err)
	}
	if malPullDue(ctx, st) {
		t.Error("the list is read again although checking it is off")
	}
}

func TestAFailedRestoreIsTold(t *testing.T) {
	st, ctx := openStore(t), t.Context()
	if err := tellRestoreFailed(ctx, st, errors.New("rename: access denied")); err != nil {
		t.Fatal(err)
	}
	if err := tellRestoreFailed(ctx, st, db.ErrNotBackup); err != nil {
		t.Fatal(err)
	}
	all, err := st.Notifications(ctx, true, 10)
	if err != nil || len(all) != 2 {
		t.Fatalf("%d notifications, %v", len(all), err)
	}
	if strings.Contains(all[1].Body, "denied") || !strings.Contains(all[1].Body, "again") || !strings.Contains(all[0].Body, "damaged") {
		t.Errorf("told %q and %q", all[1].Body, all[0].Body)
	}
}

func TestTheFolderThatIsStillNeededIsToldOnce(t *testing.T) {
	old, elsewhere := t.TempDir(), t.TempDir()
	t.Setenv("LOCALAPPDATA", elsewhere)
	if err := os.MkdirAll(config.DefaultDataDir(), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := install.NoteMoved(old); err != nil {
		t.Fatal(err)
	}
	if got := install.MovedFrom(); got != old || install.MovedFrom() != "" {
		t.Errorf("moved from %q", got)
	}
	st, ctx := openStore(t), t.Context()
	for _, cache := range []string{filepath.Join(old, "cache"), filepath.Join(elsewhere, "cache")} {
		if err := tellMoved(ctx, st, old, config.Config{CacheDir: cache}); err != nil {
			t.Fatal(err)
		}
	}
	all, err := st.Notifications(ctx, true, 10)
	if err != nil || len(all) != 1 || all[0].Body != "Your episodes stay in "+old+", so keep that folder." {
		t.Errorf("told %+v, %v", all, err)
	}
}

func TestARestoreIsNotAnUpdate(t *testing.T) {
	asVersion(t, "2026.12.21")
	announced := func(restored bool) int {
		st, ctx := openStore(t), t.Context()
		if err := st.SetSetting(ctx, "update.version", "2026.12.14"); err != nil {
			t.Fatal(err)
		}
		if restored {
			if err := keepRunningVersion(ctx, st); err != nil {
				t.Fatal(err)
			}
		}
		u := update.New(st, "", t.TempDir(), quiet())
		u.Started(ctx)
		u.Serving(ctx)
		all, err := st.Notifications(ctx, true, 10)
		if err != nil {
			t.Fatal(err)
		}
		return len(all)
	}
	if n := announced(false); n != 1 {
		t.Errorf("a real update was announced %d times", n)
	}
	if n := announced(true); n != 0 {
		t.Errorf("a restored backup was announced as an update")
	}
}

func TestTheLogStaysWithinItsLimit(t *testing.T) {
	for _, stuck := range []bool{false, true} {
		dir := t.TempDir()
		path := filepath.Join(dir, config.Name+".log")
		s := &logSink{}
		s.open(dir)
		t.Cleanup(func() {
			debug.SetCrashOutput(nil, debug.CrashOptions{})
			s.file.Close()
		})
		if stuck {
			if err := os.MkdirAll(filepath.Join(path+".1", "kept"), 0o755); err != nil {
				t.Fatal(err)
			}
		}
		s.Write([]byte("the first lines\n"))
		s.wrote = logFileLimit
		s.Write([]byte("the last line\n"))
		s.Write([]byte("after\n"))
		if body, _ := os.ReadFile(path); string(body) != "after\n" {
			t.Errorf("stuck %v: the log holds %q after its limit", stuck, body)
		}
		if older, _ := os.ReadFile(path + ".1"); !stuck && !strings.Contains(string(older), "the last line") {
			t.Errorf("the older lines are gone: %q", older)
		}
	}
}
