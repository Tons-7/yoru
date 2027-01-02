package main

import (
	"context"
	"errors"
	"fmt"
	"io/fs"
	"log/slog"
	"net"
	"os"
	"strconv"
	"sync"
	"time"

	"modernc.org/sqlite"
	sqlite3 "modernc.org/sqlite/lib"

	"yoru/internal/config"
	"yoru/internal/db"
	"yoru/internal/jobs"
	"yoru/internal/proc"
	"yoru/internal/store"
	"yoru/internal/torrent"
	"yoru/internal/update"
)

type told struct {
	title, words string
	cause        error
}

func (t told) Error() string { return t.words }
func (t told) Unwrap() error { return t.cause }

type steppedBack struct{ error }

func (s steppedBack) Unwrap() error { return s.error }

var errNeverServed = errors.New("this version stopped twice before it was ready")

type attempt struct {
	exe      string
	handover bool
	earlier  int
	claimed  bool
	serving  bool
	relaunch func(exe string) error
	log      *slog.Logger
}

func newAttempt(exe string, handover bool, log *slog.Logger) *attempt {
	return &attempt{exe: exe, handover: handover, earlier: update.UnfinishedStarts(exe), relaunch: update.Relaunch, log: log}
}

func (a *attempt) watched() bool {
	return a.exe != "" && (a.handover || a.earlier > 0) && update.HasPrevious(a.exe)
}

func (a *attempt) claim() error {
	a.claimed = true
	if err := update.Settle(a.exe); err != nil {
		a.log.Warn("an update stopped halfway and the app's old files could not be put back", "err", err)
	}
	if !a.watched() {
		return nil
	}
	if a.earlier >= 2 {
		return errNeverServed
	}
	update.NoteStarts(a.exe, a.earlier+1)
	return nil
}

func (a *attempt) ended(stopped bool, err error) error {
	switch {
	case a.serving:
		return err
	case stopped:
		if a.claimed && a.watched() {
			update.NoteStarts(a.exe, max(a.earlier, 1))
		}
		return nil
	case err == nil || !a.claimed || !a.watched():
		return err
	}
	outside := outsideCause(err)
	if rerr := update.Rollback(a.exe); rerr != nil {
		a.log.Error("restore the previous version", "err", rerr)
		return err
	}
	if outside == "" {
		update.RememberFailed(a.exe)
	}
	a.log.Warn("this version failed to start; the previous one is back", "err", err)
	if rerr := a.relaunch(a.exe); rerr != nil {
		a.log.Error("start the previous version", "err", rerr)
		return err
	}
	if outside != "" {
		return told{title: "The update didn't finish", words: outside + " The previous version is back.", cause: err}
	}
	return steppedBack{err}
}

func outsideCause(err error) string {
	code := 0
	if e, ok := errors.AsType[*sqlite.Error](err); ok {
		code = e.Code() & 0xff
	}
	switch {
	case code == sqlite3.SQLITE_FULL || proc.DiskFull(err):
		return "The drive with Yoru's data is full. Free some space, then update again."
	case code == sqlite3.SQLITE_BUSY || code == sqlite3.SQLITE_LOCKED:
		return "Another program is using Yoru's database. Close it, then update again."
	case code == sqlite3.SQLITE_CANTOPEN || code == sqlite3.SQLITE_READONLY || code == sqlite3.SQLITE_IOERR || errors.Is(err, fs.ErrPermission):
		return "Yoru couldn't use its data folder. Check its drive, then update again."
	case code == sqlite3.SQLITE_CORRUPT || code == sqlite3.SQLITE_NOTADB:
		return "Yoru's data is damaged."
	}
	return ""
}

func cannotUse(dir string, cause error) error {
	return told{cause: cause, words: fmt.Sprintf("Yoru can't use its data folder, %s. "+
		"Check that the folder can be written to and that its drive has room, then start Yoru again.", dir)}
}

func takenByAnother(cfg config.Config) error {
	return fmt.Errorf("Another Yoru on this computer already uses %s. It may be open in another user account. "+
		"Exit it, or change addr in %s, then start Yoru again.", cfg.Addr, cfg.ConfigPath())
}

func olderRunning(running string) error {
	if running == "" || !update.Newer(update.Version, running) {
		return nil
	}
	return fmt.Errorf("Yoru %s is still running. Exit it first, then start this one (%s).", running, update.Version)
}

func tellRestoreFailed(ctx context.Context, st *store.Store, cause error) error {
	body := "Yoru still has the data from before. Restore the backup again."
	if errors.Is(cause, db.ErrNotBackup) {
		body = "The backup file was damaged. Yoru still has the data from before."
	} else if errors.Is(cause, db.ErrNewerBackup) {
		body = "The backup comes from a newer Yoru. Update Yoru, then restore it again. Yoru still has the data from before."
	}
	_, err := st.AddNotification(ctx, store.Notification{Kind: "restore", Title: "The backup wasn't restored", Body: body})
	return err
}

func tellRepaired(ctx context.Context, st *store.Store, copied bool) error {
	body := "Yoru's data was damaged and there was no good copy, so Yoru started empty. Sign in again to get your list back."
	if copied {
		body = "Yoru's data was damaged, so the last good copy is in use. Anything newer is missing."
	}
	_, err := st.AddNotification(ctx, store.Notification{Kind: "restore", Title: "Yoru's data was repaired", Body: body})
	return err
}

func tellMoved(ctx context.Context, st *store.Store, folder string, cfg config.Config) error {
	if folder == "" {
		return nil
	}
	stays := ""
	switch episodes, history := torrent.Within(folder, cfg.CacheDir), torrent.Within(folder, cfg.DataDir()); {
	case episodes && history:
		stays = "Your episodes and history stay"
	case episodes:
		stays = "Your episodes stay"
	case history:
		stays = "Your history stays"
	default:
		return nil
	}
	_, err := st.AddNotification(ctx, store.Notification{Kind: store.NotifyUpdate, Title: "Yoru is now in Applications",
		Body: stays + " in " + folder + ", so keep that folder."})
	return err
}

func tellAppLeftOut(ctx context.Context, st *store.Store, why string) error {
	_, err := st.AddNotification(ctx, store.Notification{Kind: store.NotifyUpdate, Title: "Yoru's new app couldn't be added",
		Body: "Yoru " + update.Version + " runs in your browser for now. Download it again from Yoru's page to get the app. (" + why + ")"})
	return err
}

func keepRunningVersion(ctx context.Context, st *store.Store) error {
	return st.SetSetting(ctx, "update.version", update.Version)
}

func noteRunning(ctx context.Context, system, path string) error {
	if system != "darwin" && system != "linux" {
		return nil
	}
	err := os.WriteFile(path, []byte(strconv.Itoa(os.Getpid())), 0o644)
	if ctx.Err() != nil {
		os.Remove(path)
	}
	return err
}

func lockSoon(ctx context.Context, path string, wait time.Duration) (func(), error) {
	for end := time.Now().Add(wait); ; {
		unlock, err := proc.Lock(path)
		if err == nil || errors.Is(err, proc.ErrHeld) || !time.Now().Before(end) {
			return unlock, err
		}
		select {
		case <-ctx.Done():
			return nil, ctx.Err()
		case <-time.After(250 * time.Millisecond):
		}
	}
}

func oneAddressOnly(addr string) bool {
	host, _, err := net.SplitHostPort(addr)
	if err != nil {
		return false
	}
	ip := net.ParseIP(host)
	return ip != nil && !ip.IsLoopback() && !ip.IsUnspecified()
}

func tlsProblem(cfg config.Config) string {
	switch {
	case cfg.TLSCert != "" && cfg.TLSKey == "":
		return "config.toml has tls_cert but no tls_key, so your own HTTPS certificate is not used."
	case cfg.TLSCert == "" && cfg.TLSKey != "":
		return "config.toml has tls_key but no tls_cert, so your own HTTPS certificate is not used."
	}
	return ""
}

func iconAppears(ctx context.Context, shown func() bool, wait time.Duration) bool {
	for end := time.Now().Add(wait); !shown(); {
		if !time.Now().Before(end) {
			return false
		}
		select {
		case <-ctx.Done():
			return false
		case <-time.After(time.Second):
		}
	}
	return true
}

func malPullDue(ctx context.Context, st *store.Store) bool {
	if syncPulls(ctx, st) {
		return true
	}
	pulled, err := st.Setting(ctx, "mal.pulled_at")
	return err == nil && pulled == ""
}

type firstRuns struct{ left sync.WaitGroup }

func (f *firstRuns) of(run jobs.Func) jobs.Func {
	f.left.Add(1)
	done := sync.OnceFunc(f.left.Done)
	return func(ctx context.Context) error {
		defer done()
		return run(ctx)
	}
}

func (f *firstRuns) wait(ctx context.Context, limit time.Duration) {
	all := make(chan struct{})
	go func() {
		f.left.Wait()
		close(all)
	}()
	select {
	case <-all:
	case <-ctx.Done():
	case <-time.After(limit):
	}
}
