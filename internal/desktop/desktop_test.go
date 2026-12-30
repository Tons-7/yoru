package desktop

import (
	"context"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"testing"
	"time"

	"yoru/internal/config"
	"yoru/internal/proc"
)

const (
	standInNotes = "YORU_APP_STAND_IN"
	standInWaits = "YORU_APP_WAITS"
	standInSays  = "YORU_APP_SAYS"
	standInExit  = "YORU_APP_EXIT"
	serverBeside = "YORU_SERVER_STAND_IN"
)

func TestMain(m *testing.M) {
	if yoru := os.Getenv(serverBeside); yoru != "" {
		os.Unsetenv(serverBeside)
		proc.KillChildrenOnExit()
		opensWithin = 300 * time.Millisecond
		if Beside(yoru, quiet()).Open(context.Background()) != nil {
			os.Exit(9)
		}
		os.Exit(0)
	}
	if notes := os.Getenv(standInNotes); notes != "" {
		appStandIn(notes)
	}
	os.Exit(m.Run())
}

func appStandIn(notes string) {
	note := func(text string) {
		f, err := os.OpenFile(notes, os.O_CREATE|os.O_APPEND|os.O_WRONLY, 0o644)
		if err != nil {
			os.Exit(8)
		}
		fmt.Fprintln(f, text)
		f.Close()
	}
	note(strings.Join(os.Args[1:], " "))
	fmt.Print(os.Getenv(standInSays))
	if wait, err := time.ParseDuration(os.Getenv(standInWaits)); err == nil {
		time.Sleep(min(wait, 10*time.Second))
		note("waited")
	}
	code, _ := strconv.Atoi(os.Getenv(standInExit))
	os.Exit(code)
}

func quiet() *slog.Logger { return slog.New(slog.NewTextHandler(io.Discard, nil)) }

func putApp(t *testing.T, yoru string) {
	t.Helper()
	src, err := os.Open(os.Args[0])
	if err != nil {
		t.Fatal(err)
	}
	defer src.Close()
	dst, err := os.OpenFile(config.DesktopExe(yoru), os.O_CREATE|os.O_TRUNC|os.O_WRONLY, 0o755)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := io.Copy(dst, src); err != nil {
		t.Fatal(err)
	}
	dst.Close()
}

func standIn(t *testing.T) (app *App, notes func() []string) {
	t.Helper()
	dir := t.TempDir()
	yoru := filepath.Join(dir, config.ExeName(config.Name))
	putApp(t, yoru)
	file := filepath.Join(t.TempDir(), "notes.txt")
	t.Setenv(standInNotes, file)
	return Beside(yoru, quiet()), func() []string {
		raw, _ := os.ReadFile(file)
		return strings.Split(strings.TrimRight(string(raw), "\r\n"), "\n")
	}
}

func shorten(t *testing.T, limit *time.Duration, to time.Duration) {
	was := *limit
	*limit = to
	t.Cleanup(func() { *limit = was })
}

func TestWithoutTheFileThereIsNoApp(t *testing.T) {
	var none *App
	empty := Beside(filepath.Join(t.TempDir(), "yoru.exe"), quiet())
	for name, app := range map[string]*App{"no app": none, "an empty folder": empty, "no program": Beside("", quiet())} {
		if app.Here() || app.Version() != "" {
			t.Errorf("%s: found an app", name)
		}
	}
	if err := empty.Open(t.Context()); err == nil {
		t.Error("opened an app that isn't there")
	}
	if err := os.Mkdir(config.DesktopExe(empty.yoru), 0o755); err != nil {
		t.Fatal(err)
	}
	if empty.Here() {
		t.Error("a folder counts as the app")
	}
}

func TestOpeningSaysWhetherItWorked(t *testing.T) {
	app, notes := standIn(t)
	if err := app.Open(t.Context()); err != nil {
		t.Errorf("handing over to the open window failed: %v", err)
	}
	if err := app.Play(t.Context(), 21, 13); err != nil {
		t.Error(err)
	}
	if got := notes(); !slices.Equal(got, []string{"", "--play yoru://watch/21/13"}) {
		t.Errorf("started with %q", got)
	}
	t.Setenv(standInExit, "1")
	if app.Open(t.Context()) == nil {
		t.Error("an app that ended with an error counts as open")
	}
	if err := os.WriteFile(config.DesktopExe(app.yoru), []byte("not a program"), 0o755); err != nil {
		t.Fatal(err)
	}
	if app.Open(t.Context()) == nil {
		t.Error("a damaged app counts as open")
	}
}

func TestAnOpenWindowIsNotWaitedFor(t *testing.T) {
	app, notes := standIn(t)
	shorten(t, &opensWithin, 300*time.Millisecond)
	t.Setenv(standInWaits, "1500ms")
	from := time.Now()
	if err := app.Open(t.Context()); err != nil || time.Since(from) > 1200*time.Millisecond {
		t.Errorf("%v after %v", err, time.Since(from))
	}
	for end := time.Now().Add(8 * time.Second); !slices.Contains(notes(), "waited"); time.Sleep(50 * time.Millisecond) {
		if time.Now().After(end) {
			t.Fatal("the app was stopped")
		}
	}
	time.Sleep(200 * time.Millisecond)
}

func TestTheAppIsAskedToClose(t *testing.T) {
	app, notes := standIn(t)
	for _, c := range []struct {
		exit, how string
		fails     bool
	}{
		{"0", "closed", false}, {"3", "not open", false}, {"5", "still open", false}, {"1", "unknown", true},
	} {
		t.Setenv(standInExit, c.exit)
		if how, err := app.Quit(false); how != c.how || (err != nil) != c.fails {
			t.Errorf("exit code %s: %q, %v", c.exit, how, err)
		}
	}
	app.Quit(true)
	if got := notes(); got[0] != "--quit" || got[4] != "--quit-for-update" {
		t.Errorf("asked with %q", got)
	}
	shorten(t, &quitsWithin, 300*time.Millisecond)
	t.Setenv(standInWaits, "9s")
	from := time.Now()
	if _, err := app.Quit(false); !errors.Is(err, errSlow) || time.Since(from) > 5*time.Second {
		t.Errorf("an app that never answers: %v after %v", err, time.Since(from))
	}
}

func TestAlertsGoToTheApp(t *testing.T) {
	app, notes := standIn(t)
	if err := app.Notify(t.Context(), []int64{41, 42}); err != nil {
		t.Error(err)
	}
	if got := notes(); !slices.Equal(got, []string{"--notify 41,42"}) {
		t.Errorf("asked with %q", got)
	}
	t.Setenv(standInExit, "4")
	if err := app.Notify(t.Context(), []int64{43}); !errors.Is(err, ErrAlertsOff) {
		t.Errorf("alerts off: %v", err)
	}
	t.Setenv(standInExit, "101")
	if err := app.Notify(t.Context(), []int64{43}); err == nil || errors.Is(err, ErrAlertsOff) {
		t.Errorf("a crash: %v", err)
	}
}

func TestTheVersionIsAskedOncePerFile(t *testing.T) {
	app, notes := standIn(t)
	t.Setenv(standInSays, "2026.12.30\r\n")
	for range 3 {
		if got := app.Version(); got != "2026.12.30" {
			t.Fatalf("version %q", got)
		}
	}
	if got := notes(); !slices.Equal(got, []string{"--version"}) {
		t.Errorf("asked %q, want once", got)
	}
	t.Setenv(standInSays, "2026.12.31")
	later := time.Now().Add(time.Hour)
	if err := os.Chtimes(config.DesktopExe(app.yoru), later, later); err != nil {
		t.Fatal(err)
	}
	if got := app.Version(); got != "2026.12.31" {
		t.Errorf("after the file changed: %q", got)
	}
	for _, said := range []string{"", "<b>", "Yoru 2026", strings.Repeat("1", 5000)} {
		t.Setenv(standInSays, said)
		later = later.Add(time.Hour)
		os.Chtimes(config.DesktopExe(app.yoru), later, later)
		if got := app.Version(); got != "" {
			t.Errorf("took %q as a version", got)
		}
	}
	asked := len(notes())
	app.Version()
	if len(notes()) != asked {
		t.Error("an app that can't say its version is asked again at once")
	}
}

func TestTheAppOutlivesTheServer(t *testing.T) {
	app, notes := standIn(t)
	t.Setenv(standInWaits, "2s")
	probe := exec.Command(os.Args[0], "-test.run=^$")
	probe.Env = []string{"SystemRoot=" + os.Getenv("SystemRoot")}
	noConsole(probe)
	config.Detach(probe)
	if err := probe.Start(); err != nil {
		t.Skip("programs started here can't leave their group:", err)
	}
	probe.Wait()
	server := exec.Command(os.Args[0])
	server.Env = append(os.Environ(), serverBeside+"="+app.yoru)
	noConsole(server)
	if err := server.Run(); err != nil {
		t.Fatal(err)
	}
	if slices.Contains(notes(), "waited") {
		t.Fatal("the server waited for the app")
	}
	for end := time.Now().Add(8 * time.Second); !slices.Contains(notes(), "waited"); time.Sleep(50 * time.Millisecond) {
		if time.Now().After(end) {
			t.Fatal("the app ended with the server")
		}
	}
	time.Sleep(200 * time.Millisecond)
}
