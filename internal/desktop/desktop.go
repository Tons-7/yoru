package desktop

import (
	"context"
	"errors"
	"fmt"
	"io/fs"
	"log/slog"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"strconv"
	"strings"
	"sync"
	"time"

	"yoru/internal/config"
)

const (
	playArg    = "--play"
	notifyArg  = "--notify"
	quitArg    = "--quit"
	updateArg  = "--quit-for-update"
	versionArg = "--version"
)

const (
	exitDone      = 0
	exitNotOpen   = 3
	exitAlertsOff = 4
	exitStillOpen = 5
)

var (
	ErrAlertsOff = errors.New("alerts are off in the app")
	errSlow      = errors.New("the app took too long to answer")
)

var (
	opensWithin    = 3 * time.Second
	quitsWithin    = 7 * time.Second
	notifiesWithin = 30 * time.Second
	answersWithin  = 5 * time.Second
	askAgainAfter  = time.Minute
)

type App struct {
	yoru string
	log  *slog.Logger

	mu      sync.Mutex
	file    string
	version string
	failed  time.Time
}

func Beside(yoru string, log *slog.Logger) *App { return &App{yoru: yoru, log: log} }

func (a *App) Here() bool { return a != nil && config.HasDesktop(a.yoru) }

func (a *App) Open(ctx context.Context, args ...string) error {
	cmd, ended, err := a.start(nil, args...)
	if err != nil {
		return err
	}
	select {
	case <-ended:
		if code := cmd.ProcessState.ExitCode(); code != exitDone {
			return fmt.Errorf("the app ended with %d", code)
		}
	case <-time.After(opensWithin):
	case <-ctx.Done():
	}
	return nil
}

func (a *App) Play(ctx context.Context, animeID, episode int) error {
	return a.Open(ctx, playArg, fmt.Sprintf("yoru://watch/%d/%d", animeID, episode))
}

func (a *App) Quit(forUpdate bool) (string, error) {
	arg := quitArg
	if forUpdate {
		arg = updateArg
	}
	code, err := a.ask(context.Background(), quitsWithin, nil, arg)
	switch {
	case err != nil:
		return "unknown", err
	case code == exitDone:
		return "closed", nil
	case code == exitNotOpen:
		return "not open", nil
	case code == exitStillOpen:
		return "still open", nil
	}
	return "unknown", fmt.Errorf("the app ended with %d", code)
}

func (a *App) Notify(ctx context.Context, ids []int64) error {
	list := make([]string, len(ids))
	for i, id := range ids {
		list[i] = strconv.FormatInt(id, 10)
	}
	code, err := a.ask(ctx, notifiesWithin, nil, notifyArg, strings.Join(list, ","))
	switch {
	case err != nil:
		return err
	case code == exitAlertsOff:
		return ErrAlertsOff
	case code != exitDone:
		return fmt.Errorf("the app ended with %d", code)
	}
	return nil
}

var versionShape = regexp.MustCompile(`^[0-9A-Za-z][0-9A-Za-z.+-]{0,39}$`)

func (a *App) Version() string {
	if !a.Here() {
		return ""
	}
	info, err := os.Stat(config.DesktopExe(a.yoru))
	if err != nil {
		return ""
	}
	file := fmt.Sprintf("%d %d", info.Size(), info.ModTime().UnixNano())
	a.mu.Lock()
	defer a.mu.Unlock()
	if a.file == file && (a.version != "" || time.Since(a.failed) < askAgainAfter) {
		return a.version
	}
	a.file, a.version = file, ""
	out := &firstBytes{}
	code, err := a.ask(context.Background(), answersWithin, out, versionArg)
	said := strings.TrimSpace(string(out.kept))
	if err != nil || code != exitDone || !versionShape.MatchString(said) {
		a.failed = time.Now()
		a.log.Warn("the app doesn't say its version", "exit", code, "err", err)
		return ""
	}
	a.version = said
	return said
}

type firstBytes struct{ kept []byte }

func (f *firstBytes) Write(p []byte) (int, error) {
	f.kept = append(f.kept, p[:min(len(p), 100-len(f.kept))]...)
	return len(p), nil
}

func (a *App) ask(ctx context.Context, wait time.Duration, out *firstBytes, args ...string) (int, error) {
	cmd, ended, err := a.start(out, args...)
	if err != nil {
		return -1, err
	}
	ctx, cancel := context.WithTimeout(ctx, wait)
	defer cancel()
	select {
	case <-ended:
		return cmd.ProcessState.ExitCode(), nil
	case <-ctx.Done():
		cmd.Process.Kill()
		<-ended
		return -1, errSlow
	}
}

func (a *App) start(out *firstBytes, args ...string) (*exec.Cmd, <-chan struct{}, error) {
	if !a.Here() {
		return nil, nil, fs.ErrNotExist
	}
	cmd := a.command(out, args...)
	config.Detach(cmd)
	err := cmd.Start()
	if errors.Is(err, fs.ErrPermission) {
		cmd = a.command(out, args...)
		err = cmd.Start()
	}
	if err != nil {
		return nil, nil, err
	}
	ended := make(chan struct{})
	go func() {
		cmd.Wait()
		close(ended)
	}()
	return cmd, ended, nil
}

func (a *App) command(out *firstBytes, args ...string) *exec.Cmd {
	exe := config.DesktopExe(a.yoru)
	cmd := exec.Command(exe, args...)
	cmd.Dir = filepath.Dir(exe)
	cmd.WaitDelay = time.Second
	if out != nil {
		cmd.Stdout = out
	}
	noConsole(cmd)
	return cmd
}
