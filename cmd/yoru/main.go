package main

//go:generate go run github.com/tc-hib/go-winres@v0.3.3 simply --arch amd64,arm64 --product-name Yoru --file-description Yoru --manifest gui --icon ../../web/public/icon-512.png --out rsrc

import (
	"bytes"
	"cmp"
	"context"
	"crypto/tls"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"log/slog"
	"net"
	"net/http"
	"net/url"
	"os"
	"os/exec"
	"os/signal"
	"path/filepath"
	"runtime"
	"runtime/debug"
	"slices"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"syscall"
	"time"
	_ "time/tzdata"

	"yoru/internal/anilist"
	"yoru/internal/certs"
	"yoru/internal/config"
	"yoru/internal/corpus"
	"yoru/internal/db"
	"yoru/internal/deps"
	"yoru/internal/desktop"
	"yoru/internal/engine"
	"yoru/internal/indexer"
	"yoru/internal/install"
	"yoru/internal/jobs"
	"yoru/internal/library"
	"yoru/internal/mal"
	"yoru/internal/metadata"
	"yoru/internal/owner"
	"yoru/internal/player"
	"yoru/internal/power"
	"yoru/internal/proc"
	"yoru/internal/push"
	"yoru/internal/score"
	"yoru/internal/server"
	"yoru/internal/shortcut"
	"yoru/internal/store"
	"yoru/internal/torrent"
	"yoru/internal/transcode"
	"yoru/internal/tray"
	"yoru/internal/tunnel"
	"yoru/internal/update"
)

func windowWanted() bool {
	if v := strings.ToLower(config.Env("NO_WINDOW")); v == "1" || v == "true" {
		return false
	}
	return !slices.ContainsFunc(os.Args[1:], func(arg string) bool {
		return arg == "--no-window" || arg == "-no-window"
	})
}

func screenHere(system string) bool {
	return system != "linux" || os.Getenv("DISPLAY") != "" || os.Getenv("WAYLAND_DISPLAY") != ""
}

func startedInTray() bool {
	return slices.Contains(os.Args[1:], shortcut.TrayArg)
}

func interval(st *store.Store, key string, fallback time.Duration) time.Duration {
	prefs, err := st.Prefs(context.Background(), 0)
	if err != nil {
		return fallback
	}
	if secs := prefs.Int(key); secs >= 60 {
		return time.Duration(secs) * time.Second
	}
	return fallback
}

func syncEvery(st *store.Store) time.Duration {
	return min(max(interval(st, "sync.poll_seconds", 15*time.Minute), store.SyncMinSeconds*time.Second), store.SyncMaxSeconds*time.Second)
}

func syncPulls(ctx context.Context, st *store.Store) bool {
	prefs, err := st.Prefs(ctx, 0)
	return err != nil || prefs.Bool("sync.auto")
}

func newTorrentEngine(cfg config.Config, log *slog.Logger) (*engine.Engine, error) {
	upload := cfg.Torrent.UploadLimitBytes
	if upload == 0 {
		upload = 4 << 20
	}
	return engine.New(engine.Options{
		CacheDir:     cfg.CacheDir,
		SessionDir:   filepath.Join(cfg.CacheDir, library.EngineSessionDirName),
		ListenPort:   cfg.Torrent.PeerPort(),
		PeerLimit:    cfg.Torrent.PeerLimit,
		UploadLimit:  upload,
		DisableUPnP:  !cfg.Torrent.UPnPEnabled(),
		AwaitLimits:  true,
		CloseStreams: runtime.GOOS == "android",
	}, log)
}

func debounce(wait time.Duration, fn func()) func() {
	var pending atomic.Bool
	return func() {
		if pending.CompareAndSwap(false, true) {
			time.AfterFunc(wait, func() {
				pending.Store(false)
				fn()
			})
		}
	}
}

func parseStreamID(id string) (animeID, episode int, ok bool) {
	id = transcode.BaseID(id)
	dash := strings.LastIndexByte(id, '-')
	if dash <= 0 {
		return 0, 0, false
	}
	animeID, err := strconv.Atoi(id[:dash])
	if err != nil {
		return 0, 0, false
	}
	episode, err = strconv.Atoi(id[dash+1:])
	if err != nil {
		return 0, 0, false
	}
	return animeID, episode, true
}

func anilistClientID(ctx context.Context, st *store.Store, cfg config.Config) string {
	if id, _ := st.Setting(ctx, "anilist.client_id"); id != "" {
		return id
	}
	return cfg.AniList.ClientID
}

func newMAL(ctx context.Context, cfg config.Config, st *store.Store, log *slog.Logger) *mal.Client {
	id, secret := server.MALCredentials(ctx, st, cfg)
	client := mal.New(log,
		mal.WithCredentials(id, secret),
		mal.OnToken(func(t mal.Token) {
			values := map[string]string{
				"mal.token":         t.Access,
				"mal.refresh.token": t.Refresh,
				"mal.expires_at":    strconv.FormatInt(t.Expires.Unix(), 10),
			}
			err := st.SetSettings(context.Background(), values)
			for try := 1; err != nil && try < 4; try++ {
				time.Sleep(time.Duration(try) * 250 * time.Millisecond)
				err = st.SetSettings(context.Background(), values)
			}
			if err != nil {
				log.Warn("persist mal token", "err", err)
			}
		}))

	access, _ := st.Setting(ctx, "mal.token")
	if access == "" {
		if id != "" {
			log.Info("myanimelist not connected", "connect", "http://"+cfg.Addr+"/api/mal/auth/login")
		}
		return client
	}

	refresh, _ := st.Setting(ctx, "mal.refresh.token")
	expires, _ := st.SettingInt(ctx, "mal.expires_at")
	client.SetToken(mal.Token{
		Access:  access,
		Refresh: refresh,
		Expires: time.Unix(int64(expires), 0),
	})

	name, _ := st.Setting(ctx, "mal.user_name")
	log.Info("myanimelist connected", "user", name)
	return client
}

const fromAppArg = "--from-app"

func opensAsApp(goos, exe string, args []string) bool {
	return goos == "darwin" && len(args) == 0 && strings.HasSuffix(filepath.ToSlash(filepath.Dir(exe)), ".app/Contents/MacOS")
}

func leaveTheApp() bool {
	exe, err := os.Executable()
	if err != nil || !opensAsApp(runtime.GOOS, exe, os.Args[1:]) {
		return false
	}
	cmd := exec.Command(exe, fromAppArg)
	config.Detach(cmd)
	return cmd.Start() == nil
}

func main() {
	if slices.Contains(os.Args[1:], "--version") {
		fmt.Println(update.Version)
		return
	}
	if len(os.Args) == 4 && os.Args[1] == "--carry" {
		if err := config.Carry(os.Args[2], os.Args[3]); err != nil {
			fmt.Fprintln(os.Stderr, "Yoru:", err)
			os.Exit(1)
		}
		exe, err := os.Executable()
		if err == nil {
			err = shortcut.Moved(filepath.Join(os.Args[2], config.Name), exe)
		}
		if err != nil {
			fmt.Fprintln(os.Stderr, "Yoru: starting at sign-in still opens the older one:", err)
		}
		return
	}
	if leaveTheApp() {
		return
	}
	moverWatches := os.Getenv(install.Quiet) != ""
	os.Unsetenv(install.Quiet)
	update.WaitFor(os.Args[1:], time.Minute)
	out := &logSink{earlyDir: config.DefaultDataDir()}
	log := slog.New(slog.NewTextHandler(out, nil))
	slog.SetDefault(log)
	if err := run(log, out); err != nil {
		plain, _ := errors.AsType[told](err)
		log.Error("fatal", "err", err, "cause", plain.cause)
		out.keepEarly()
		if _, back := errors.AsType[steppedBack](err); !back && !moverWatches {
			proc.Alert(cmp.Or(plain.title, "Yoru could not start"), err.Error())
		}
		if moverWatches && errors.Is(err, errAnotherYoru) {
			os.Exit(install.InUse)
		}
		os.Exit(1)
	}
}

var errAnotherYoru = errors.New("Another Yoru is using the same data folder. If it is still starting, which can take a few minutes after an update, wait for it. Otherwise exit it, then start Yoru again.")

type logSink struct {
	mu     sync.Mutex
	file   *os.File
	early  bytes.Buffer
	closed bool
	wrote  int64

	earlyDir string
}

const logFileLimit = 32 << 20

const handoverLockWait = 3 * time.Minute

const menuWaits = 300 * time.Millisecond

func (s *logSink) rotate() {
	path := s.file.Name()
	debug.SetCrashOutput(nil, debug.CrashOptions{})
	s.file.Close()
	s.file, s.wrote = nil, 0
	mode := os.O_WRONLY | os.O_CREATE | os.O_APPEND
	if err := os.Rename(path, path+".1"); err != nil {
		mode |= os.O_TRUNC
	}
	f, err := os.OpenFile(path, mode, 0o644)
	if err != nil {
		s.closed = true
		return
	}
	s.file = f
	debug.SetCrashOutput(f, debug.CrashOptions{})
}

func (s *logSink) Write(p []byte) (int, error) {
	s.mu.Lock()
	switch {
	case s.file != nil:
		n, _ := s.file.Write(p)
		if s.wrote += int64(n); s.wrote >= logFileLimit {
			s.rotate()
		}
	case !s.closed:
		s.early.Write(p)
	}
	s.mu.Unlock()
	os.Stdout.Write(p)
	return len(p), nil
}

func (s *logSink) open(dir string) {
	path := filepath.Join(dir, config.Name+".log")
	var f *os.File
	var err error
	if rerr := os.Rename(path, path+".1"); rerr != nil && !errors.Is(rerr, fs.ErrNotExist) {
		f, err = os.OpenFile(path, os.O_WRONLY|os.O_CREATE|os.O_APPEND, 0o644)
	} else {
		f, err = os.Create(path)
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if err != nil {
		s.early, s.closed = bytes.Buffer{}, true
		return
	}
	f.Write(s.early.Bytes())
	s.early = bytes.Buffer{}
	s.file = f
	debug.SetCrashOutput(f, debug.CrashOptions{})
}

func (s *logSink) keepEarly() {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.file != nil || s.closed || s.early.Len() == 0 || s.earlyDir == "" || os.MkdirAll(s.earlyDir, 0o755) != nil {
		return
	}
	f, err := os.OpenFile(filepath.Join(s.earlyDir, config.Name+".log"), os.O_WRONLY|os.O_CREATE|os.O_APPEND, 0o644)
	if err != nil {
		return
	}
	f.Write(s.early.Bytes())
	f.Close()
	s.early.Reset()
}

func stopSignals() []os.Signal {
	out := []os.Signal{os.Interrupt, syscall.SIGTERM}
	if !signal.Ignored(syscall.SIGHUP) {
		out = append(out, syscall.SIGHUP)
	}
	return out
}

func lockOrAnswer(ctx context.Context, path string, wait time.Duration, answers func() bool) (func(), error) {
	ctx, cancel := context.WithTimeout(ctx, wait)
	defer cancel()
	answered := make(chan struct{})
	go func() {
		for !answers() {
			select {
			case <-ctx.Done():
				return
			case <-time.After(time.Second):
			}
		}
		close(answered)
	}()
	for {
		select {
		case <-ctx.Done():
			return nil, ctx.Err()
		case <-answered:
			return nil, nil
		case <-time.After(250 * time.Millisecond):
		}
		if unlock, err := proc.Lock(path); err == nil {
			return unlock, nil
		}
	}
}

func cannotListen(cfg config.Config) error {
	return fmt.Errorf("Yoru can't open its address, %s. Another program may be using it, or it isn't an address of this computer with a port, "+
		"such as 127.0.0.1:4321. Change addr in %s, or close the other program, then start Yoru again.", cfg.Addr, cfg.ConfigPath())
}

func run(log *slog.Logger, out *logSink) (failed error) {
	ours := owner.Take()
	followZone(runtime.GOOS, os.Getenv("TZ"), log)
	ctx, stop := signal.NotifyContext(context.Background(), stopSignals()...)
	defer stop()
	ctx, cancel := context.WithCancel(ctx)
	defer cancel()
	stopped := make(chan struct{})
	defer close(stopped)

	exe, _ := os.Executable()
	start := newAttempt(exe, update.Handover(os.Args[1:]), log)
	defer func() { failed = start.ended(ctx.Err() != nil, failed) }()
	log.Info("Yoru", "version", update.Version)
	config.FinderPath()

	cfg, err := config.Load()
	if err != nil {
		return err
	}
	out.earlyDir = cfg.DataDir()

	native := desktop.Beside(exe, log)
	face := &front{app: native, log: log}
	answers := func() bool { return yoruAnswers(cfg.LocalURL()) != "" }
	showRunning := func() error {
		shows := windowWanted() && !startedInTray()
		if shows {
			if err := olderRunning(yoruAnswers(cfg.LocalURL())); err != nil {
				return err
			}
		}
		log.Info("Yoru is already running; showing it", "url", cfg.LocalURL())
		if shows && !askToShow(cfg.LocalURL()) && !face.opened(ctx) {
			config.OpenApp(ctx, cfg.LocalURL(), cfg.ProfileDir(), log)
		}
		return nil
	}
	unlock, err := lockSoon(ctx, cfg.LockPath(), 5*time.Second)
	for deadline := time.Now().Add(handoverLockWait); errors.Is(err, proc.ErrHeld) && update.Handover(os.Args[1:]) && time.Now().Before(deadline); {
		select {
		case <-ctx.Done():
			return ctx.Err()
		case <-time.After(250 * time.Millisecond):
		}
		unlock, err = proc.Lock(cfg.LockPath())
	}
	if err != nil && !errors.Is(err, proc.ErrHeld) {
		if ctx.Err() != nil {
			return ctx.Err()
		}
		return cannotUse(cfg.DataDir(), err)
	}
	if err != nil {
		out.earlyDir = ""
		unlock, err = lockOrAnswer(ctx, cfg.LockPath(), time.Minute, answers)
		if errors.Is(err, context.DeadlineExceeded) {
			return errAnotherYoru
		}
		if err != nil {
			return err
		}
		if unlock == nil {
			return showRunning()
		}
		out.earlyDir = cfg.DataDir()
	}
	defer unlock()
	out.open(cfg.DataDir())
	cacheWait := time.Duration(0)
	if update.Handover(os.Args[1:]) {
		cacheWait = 30 * time.Second
	}
	foreign := library.ForeignFiles(cfg.CacheDir)
	unlockCache, err := lockCache(cfg.CacheDir, cacheWait, log)
	if err != nil {
		return err
	}
	defer unlockCache()
	claim, err := net.Listen("tcp", cfg.Addr)
	if err != nil {
		log.Error("open the address", "addr", cfg.Addr, "err", err)
		if answers() {
			return takenByAnother(cfg)
		}
		return cannotListen(cfg)
	}
	defer func() {
		if !start.serving {
			claim.Close()
		}
	}()
	if err := start.claim(); err != nil {
		return err
	}

	if err := proc.KillChildrenOnExit(); err != nil {
		log.Warn("helpers may outlive an abrupt exit", "err", err)
	}
	if keys := cfg.UnknownKeys(); len(keys) > 0 {
		log.Warn("config.toml lines ignored", "keys", keys)
	}
	if err := cfg.UnwrittenConfig(); err != nil {
		log.Warn("Yoru's folder can't be written to; what doesn't fit there is kept in the data folder",
			"cache", cfg.CacheDir, "bin", cfg.BinDir, "err", err)
	}
	if oneAddressOnly(cfg.Addr) {
		log.Warn("addr in config.toml names one address of this computer, so Yoru's own window may not open",
			"addr", cfg.Addr, "fix", "use 127.0.0.1 and turn on Settings > Phones and TVs > Allow other devices")
	}
	warnSlowDisk(log, cfg.BinDir, cfg.CacheDir, cfg.DataDir())

	restored, restoreErr := db.ApplyPendingRestore(cfg.DatabasePath())
	if restoreErr != nil {
		log.Error("restore the backup", "err", restoreErr)
	} else if restored {
		log.Info("restored a backup; the previous database is kept beside it", "path", cfg.DatabasePath()+".before-restore-*")
	}
	_, statErr := os.Stat(cfg.DatabasePath())
	freshDatabase := errors.Is(statErr, fs.ErrNotExist)
	ask := func(context.Context, string, string, string, string) (chose, asked bool) { return false, false }
	if windowWanted() && screenHere(runtime.GOOS) {
		ask = proc.Ask
	} else if config.OnPhone {
		ask = func(context.Context, string, string, string, string) (chose, asked bool) { return true, true }
	}
	data, err := openOrRecover(ctx, cfg.DatabasePath(), config.DownloadsFolder(), ask, log)
	if errors.Is(err, errLeftDamaged) {
		log.Info("closing; the damaged database was left as it is")
		cancel()
		return nil
	}
	if err != nil {
		return err
	}
	conn := data.conn
	defer conn.Close()
	restored = restored || data.copied
	freshDatabase = freshDatabase || data.anew
	log.Info("database ready", "path", cfg.DatabasePath())
	if err := conn.UnpackSubtitles(filepath.Join(cfg.DataDir(), "subtitles")); err != nil {
		log.Warn("put the backup's subtitle files back; trying again at the next start", "err", err)
	}

	st := store.New(conn)
	if freshDatabase {
		if err := st.SetSetting(ctx, db.PreviousSetting, "none"); err != nil {
			log.Warn("note that the database is new", "err", err)
		}
	}
	if restoreErr != nil {
		if err := tellRestoreFailed(ctx, st, restoreErr); err != nil {
			log.Warn("tell that the restore failed", "err", err)
		}
	}
	if config.OnPhone && (data.copied || data.anew) {
		if err := tellRepaired(ctx, st, data.copied); err != nil {
			log.Warn("tell that the data was repaired", "err", err)
		}
	}
	finishMove := func() {}
	defer func() { finishMove() }()
	go st.PruneOldAnswers(ctx)
	var alOpts []anilist.Option
	if override := config.Env("ANILIST_API"); override != "" {
		alOpts = append(alOpts, anilist.WithEndpoint(override))
	}
	al := anilist.New(log, alOpts...)
	al.SetArchive(st)

	token, err := st.EnsureSetting(ctx, "access.token", server.NewAccessToken())
	if err != nil {
		return err
	}

	switch token, _ := st.Setting(ctx, "anilist.token"); {
	case token != "":
		al.SetToken(token)
		name, _ := st.Setting(ctx, "anilist.user_name")
		if expires, _ := st.SettingInt(ctx, "anilist.expires_at"); expires > 0 {
			if left := time.Until(time.Unix(int64(expires), 0)); left < 30*24*time.Hour {
				log.Warn("anilist token expiring", "in", left.Round(time.Hour))
			}
		}
		log.Info("anilist connected", "user", name)
	case anilistClientID(ctx, st, cfg) == "":
		log.Warn("anilist not configured; search works, sync does not",
			"add", "Settings -> Trackers", "register", "https://anilist.co/settings/developer")
	default:
		log.Info("anilist not connected", "connect", "http://"+cfg.Addr+"/api/auth/login")
	}

	malClient := newMAL(ctx, cfg, st, log)

	fresh, err := push.NewKeys()
	if err != nil {
		return err
	}
	stored, err := st.EnsureSetting(ctx, "push.vapid_key", fresh.Encode())
	if err != nil {
		return err
	}
	var pusher *push.Sender
	if keys, err := push.DecodeKeys(stored); err != nil {
		log.Warn("phone alerts off", "err", err)
	} else {
		pusher = push.NewSender(keys, st, log)
	}
	bell := &alerts{
		here: func() bool { return windowWanted() && screenHere(runtime.GOOS) && native.Here() },
		show: native.Notify,
		send: func(ctx context.Context, a push.Alert, wanted func(store.PushSubscription) bool) {
			if pusher != nil {
				pusher.SendWhere(ctx, a, wanted)
			}
		},
		log: log,
	}
	st.OnNotification(func(n store.Notification) {
		ctx, cancel := context.WithTimeout(context.Background(), push.SendTime)
		defer cancel()
		if alert, ok := server.ReleaseAlert(ctx, st, n); ok {
			bell.tell(ctx, n.ID, alert)
		}
	})

	sites := indexer.NewSites()
	siteList, saved, err := server.LoadSites(ctx, st, cfg)
	if err != nil {
		log.Warn("release sites saved in the app are unreadable; using config.toml's", "err", err)
	}
	for _, err := range sites.Set(siteList) {
		log.Warn("skipping a release site", "err", err)
	}
	if general, adult := sites.Counts(); general > 0 {
		log.Info("release sources", "sites", general, "adult", adult, "saved_in_app", saved)
	} else {
		log.Warn("no release sites yet; nothing can be searched", "add", "Release sites in Settings")
	}
	if stray := cfg.StrayConfig(); stray != "" {
		log.Warn("config.toml.txt found; Yoru reads only config.toml", "path", stray)
	}
	finder := library.NewFinder(st, sites.General(), log).WithAdultIndexer(sites.Adult())
	enricher := library.NewEnricher(st, metadata.New(), log).WithAniList(al)
	ingester := library.NewIngester(st, corpus.NewFetcher(), al, log)

	importer := library.NewImporter(st, al, log)
	finder.WithHydrator(importer.Hydrate)
	malSync := library.NewMALSync(st, malClient, log)
	sync := library.NewSync(st, al, log).WithMAL(malSync).WithImporter(importer).
		WithPulls(func(ctx context.Context) bool { return syncPulls(ctx, st) })
	watcher := library.NewWatcher(st, finder, log)
	scheduler := jobs.New(log)

	torrentEngine, err := newTorrentEngine(cfg, log)
	if err != nil {
		return err
	}
	defer torrentEngine.Stop()

	torrents := torrentEngine.Client().WithCacheDir(cfg.CacheDir)
	presence := library.NewPresence(st, log)
	applyPrefs := func() bool {
		prefs, err := st.Prefs(ctx, 0)
		if err != nil {
			return false
		}
		torrents.SetLimits(library.TorrentLimits(prefs))
		presence.Apply(prefs)
		return true
	}
	if applyPrefs() {
		if err := torrentEngine.Ensure(ctx); err != nil {
			log.Warn("torrent engine not running; it starts when something needs it", "err", err)
		}
	} else {
		log.Warn("settings unreadable at start; torrents wait until they can be read")
		go func() {
			for !applyPrefs() {
				select {
				case <-ctx.Done():
					return
				case <-time.After(2 * time.Second):
				}
			}
			torrentEngine.Ensure(ctx)
		}()
	}

	desktop := player.Desktop{InFront: config.WindowInFront, Raise: config.PlayerRaiser}
	mpv := player.New(func() string { return cfg.Tool("mpv") }, "", log).WithShaders(filepath.Join(cfg.BinDir, "shaders")).WithDesktop(desktop)
	mpv.Warm()
	findVLC := func() string { return player.ResolveVLC(cfg.VLCPath()) }
	if want := cfg.VLCPath(); want != "" && findVLC() == "" {
		log.Warn("vlc_path does not exist", "path", want)
	}
	prefetcher := library.NewPrefetcher(st, finder, torrents, log)
	prefetcher.RecallSilent(ctx)
	relations := library.NewRelations(st, al, log)
	ingester.Relations = relations
	finder.WithFranchise(relations.Ensure)

	prober := transcode.NewProber(cfg.Tool("ffprobe"))
	playback := library.NewPlayback(st, finder, torrents, mpv, cfg.CacheDir, log).
		WithSync(sync).
		WithEnricher(enricher).
		WithPrefetcher(prefetcher).
		WithProber(prober).
		WithPresence(presence).
		WithPlayer("vlc", player.NewVLC(findVLC, log).WithDesktop(desktop))

	downloader := library.NewDownloader(st, prefetcher, func(ctx context.Context, animeID int) score.Preferences {
		prefs, err := st.Prefs(ctx, animeID)
		if err != nil {
			return score.DefaultPreferences()
		}
		return library.Preferences(prefs)
	}, log).WithRoom(cfg.CacheDir)
	if err := st.UnpinAll(ctx); err != nil {
		log.Warn("clear stale cache pins", "err", err)
	}
	if noted, err := st.NoteSharedFiles(ctx); err != nil {
		log.Warn("find the files that hold several episodes", "err", err)
	} else if noted > 0 {
		log.Info("episodes that share a file with another one", "count", noted)
	}
	if os.Getenv("YORU_MOBILE_DATA") == "1" {
		prefs, err := st.Prefs(ctx, 0)
		downloader.SetMetered(ctx, err != nil || prefs.String("downloads.on_mobile_data") != "continue")
	}
	downloader.Quiet(ctx)

	watcher.WithDownloader(downloader)
	playback.WithQueue(downloader)

	if live, err := torrents.Live(ctx); err != nil {
		log.Warn("list torrents for reconcile", "err", err)
	} else if matched, orphaned, err := st.ReconcileTorrents(ctx, live); err != nil {
		log.Warn("reconcile torrents", "err", err)
	} else if matched+orphaned > 0 {
		log.Info("torrents reconciled", "matched", matched, "orphaned", orphaned)
	}
	cache := library.NewCache(st, torrents, cfg.CacheDir, log).WithClaimed(prefetcher.Claimed).
		WithProtected(filepath.Dir(cfg.ConfigPath()), cfg.DataDir(), cfg.BinDir)
	cache.CarryKept(ctx)
	cache.LeaveAlone(ctx, foreign)
	playback.WithCache(cache)
	prefetcher.WithRoom(cache.MakeRoom)
	go downloader.Run(ctx)
	scheduler.Add(jobs.Job{
		Name: "cache-sweep", Every: 2 * time.Minute,
		Run: func(ctx context.Context) error { _, err := cache.Tidy(ctx); return err },
	})
	scheduler.Add(jobs.Job{
		Name: "readied-sweep", Every: time.Minute, OnStart: true,
		Run: func(ctx context.Context) error { _, err := playback.TidyReadied(ctx); return err },
	})

	var upToDate firstRuns
	scheduler.Add(jobs.Job{
		Name: "anilist-sync", Every: 15 * time.Minute, OnStart: true,
		Interval: func() time.Duration { return syncEvery(st) },
		Run:      upToDate.of(func(ctx context.Context) error { _, err := sync.Run(ctx); return err }),
	})
	scheduler.Add(jobs.Job{
		Name: "release-watch", Every: 30 * time.Minute, OnStart: true, Steady: true,
		Run: func(ctx context.Context) error {
			upToDate.wait(ctx, 30*time.Second)
			_, err := watcher.Poll(indexer.Background(ctx))
			return err
		},
	})
	scheduler.Add(jobs.Job{
		Name: "filler-data", Every: 24 * time.Hour, OnStart: true,
		Run: func(ctx context.Context) error { _, err := enricher.Fillers(ctx, false); return err },
	})
	scheduler.Add(jobs.Job{
		Name: "seadex", Every: 24 * time.Hour, OnStart: true,
		Run: func(ctx context.Context) error { _, err := enricher.SeaDex(ctx, false); return err },
	})
	scheduler.Add(jobs.Job{
		Name: "group-tiers", Every: 24 * time.Hour, OnStart: true,
		Run: func(ctx context.Context) error { _, err := enricher.GroupTiers(ctx, false); return err },
	})
	scheduler.Add(jobs.Job{
		Name: "mal-sync", Every: 15 * time.Minute, OnStart: true,
		Interval: func() time.Duration { return syncEvery(st) },
		Run: upToDate.of(func(ctx context.Context) error {
			var pullErr error
			if malPullDue(ctx, st) {
				_, pullErr = malSync.Pull(ctx)
			}
			_, runErr := malSync.Run(ctx)
			return errors.Join(pullErr, runErr)
		}),
	})

	var updater *update.Updater
	if exe != "" && update.Version != "dev" {
		updater = update.New(st, exe, filepath.Join(cfg.CacheDir, "update"), log).
			WithRestart(func() {
				face.close(true)
				cancel()
			})
		if runtime.GOOS == "android" {
			updater.OnlyLinks()
		}
		if restored {
			if err := keepRunningVersion(ctx, st); err != nil {
				log.Warn("remember the running version", "err", err)
			}
		}
		updater.Started(ctx)
		scheduler.Add(jobs.Job{
			Name: "update-check", Every: 6 * time.Hour, OnStart: true,
			Run: func(ctx context.Context) error { _, err := updater.Check(ctx); return err },
		})
	}

	streams := transcode.NewManager(
		cfg.Tool("ffmpeg"), cfg.Tool("ffprobe"),
		cfg.CacheDir, "libx264", log)
	if _, err := streams.Purge(); err != nil {
		log.Warn("purge transcode output", "err", err)
	}
	detectEncoder := func(ctx context.Context) {
		encoder := transcode.DetectEncoder(ctx, cfg.Tool("ffmpeg"), log)
		streams.SetEncoder(encoder)
		tuning := transcode.Tuning(ctx, cfg.Tool("ffmpeg"), encoder)
		streams.SetTuning(encoder, tuning)
		streams.SetToneMapper(transcode.ToneMapper(ctx, cfg.Tool("ffmpeg")))
		finder.WithHardwareTranscode(transcode.IsHardwareEncoder(encoder))
		log.Info("video encoder", "encoder", encoder, "tuning", strings.Join(tuning, " "))
		if !transcode.IsHardwareEncoder(encoder) {
			return
		}
		newer := transcode.DetectNewer(ctx, cfg.Tool("ffmpeg"), log)
		for _, codec := range newer {
			streams.SetTuning(codec, transcode.Tuning(ctx, cfg.Tool("ffmpeg"), codec))
		}
		streams.SetNewer(newer)
		if len(newer) > 0 {
			log.Info("newer video formats for devices that play them", "encoders", newer)
		}
	}
	settled := streams.Settling()
	go func() {
		defer settled()
		detectEncoder(ctx)
	}()

	subtitles := transcode.NewSubtitles(cfg.Tool("ffmpeg"))
	thumbs := transcode.NewThumbnails(ctx, cfg.Tool("ffmpeg"), log)
	depsManager := deps.New(cfg.BinDir, log)
	if removed := depsManager.RemoveObsolete(); len(removed) > 0 {
		log.Info("removed tools Yoru no longer uses", "files", removed)
	}
	depsManager.OnInstalled(func(name string) {
		if name != "ffmpeg" {
			return
		}
		ffmpeg, ffprobe := cfg.Tool("ffmpeg"), cfg.Tool("ffprobe")
		streams.UseTools(ffmpeg, ffprobe)
		prober.UseTool(ffprobe)
		subtitles.UseTool(ffmpeg)
		thumbs.UseTool(ffmpeg)
		detect, cancel := context.WithTimeout(context.Background(), 2*time.Minute)
		defer cancel()
		detectEncoder(detect)
	})

	var api *server.Server
	behind := func(ctx context.Context, sessionID string, animeID, episode int) (string, int, bool) {
		if api != nil {
			if hash, file, ok := api.DownloadBehind(ctx, sessionID); ok {
				return hash, file, true
			}
		}
		hash, file, err := st.CachedFile(ctx, animeID, strconv.Itoa(episode))
		return hash, file, err == nil && hash != ""
	}

	streams.OnArriving(func(ctx context.Context, sessionID string) int64 {
		animeID, episode, ok := parseStreamID(sessionID)
		if !ok {
			return 0
		}
		hash, _, ok := behind(ctx, sessionID, animeID, episode)
		if !ok {
			return 0
		}
		return cache.Downloaded(ctx, hash)
	})

	streams.OnSeek(func(sessionID string, fraction float64) {
		animeID, episode, ok := parseStreamID(sessionID)
		if !ok {
			return
		}
		ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
		defer cancel()

		hash, index, ok := behind(ctx, sessionID, animeID, episode)
		if !ok {
			return
		}
		live, err := torrents.Live(ctx)
		if err != nil {
			return
		}
		id, ok := live[strings.ToLower(hash)]
		if !ok {
			return
		}
		if err := torrents.PrioritiseAt(ctx, id, index, fraction); err != nil {
			log.Debug("prioritise at seek", "torrent", id, "err", err)
		}
	})

	streams.OnIdle(func(sessionID string) {
		if api == nil {
			downloader.Release(sessionID)
			return
		}
		api.SessionIdle(sessionID)
	})

	leave := func() {
		face.close(false)
		cancel()
	}
	leaver := &leaving{
		stops: func() []string { return api.ExitStops(ctx) },
		ask:   proc.Ask,
		exit:  leave,
		log:   log,
	}
	windowClosed := func() (stays bool) {
		if mode, _ := st.Setting(context.Background(), "window.on_close"); mode == "tray" && (!tray.Available || tray.Shown()) {
			log.Info("window closed; Yoru keeps running")
			return true
		}
		return false
	}
	window := &config.Window{
		Profile: cfg.ProfileDir(),
		Log:     log,
		Maximized: func() bool {
			mode, _ := st.Setting(context.Background(), "window.mode")
			return mode == "maximized"
		},
		Closed: func() {
			if !windowClosed() {
				leaver.leave(ctx, "window closed")
			}
		},
	}
	face.showBrowser = func(ctx context.Context) { window.Show(ctx, cfg.LocalURL()) }
	face.openBrowser = func(ctx context.Context) { window.Open(ctx, cfg.LocalURL()) }
	appLeft := func() (stays bool) {
		if face.leaving.Load() || ctx.Err() != nil {
			return false
		}
		if !windowWanted() || windowClosed() {
			return true
		}
		go leaver.leaveBy(ctx, "app closed", func() {
			face.stay()
			cancel()
		})
		return false
	}

	var showWindow func()
	if windowWanted() && screenHere(runtime.GOOS) {
		showWindow = func() { face.show(ctx) }
	}

	api = server.New(server.Deps{
		Config:     cfg,
		Owner:      ours,
		Streams:    streams,
		Subtitles:  subtitles,
		Thumbs:     thumbs,
		Store:      st,
		AniList:    al,
		Importer:   importer,
		Playback:   playback,
		Watcher:    watcher,
		Enricher:   enricher,
		Relations:  relations,
		Cache:      cache,
		Jobs:       scheduler,
		MAL:        malClient,
		MALSync:    malSync,
		Scanner:    library.NewScanner(st, log).WithCacheDir(cfg.CacheDir),
		Sync:       sync,
		Prefetch:   prefetcher,
		Downloader: downloader,
		Updater:    updater,
		Engine:     torrents,
		Presence:   presence,
		Relaunch: relaunchSelf(exe, func() {
			face.stay()
			cancel()
		}, log),
		Exit: func() {
			log.Info("exit chosen in the app")
			leave()
		},
		ShowWindow: showWindow,
		Desktop:    native,
		AppLeft:    appLeft,
		Token:      token,
		Player:     mpv,
		Sites:      sites,
		Push:       pusher,
		Finder:     finder,
		Deps:       depsManager,
		Log:        log,
	})
	go streams.Reap(ctx)
	finishMove = func() {
		ctx, cancel := context.WithTimeout(context.Background(), 2*time.Minute)
		defer cancel()
		api.FinishMove(ctx)
	}

	scheduler.Add(jobs.Job{
		Name: "corpus", Every: 24 * time.Hour, OnStart: true,
		Run: func(ctx context.Context) error {
			rep, err := ingester.Run(ctx, false)
			if rep.Seeded == 0 && rep.Fetched == 0 {
				return err
			}
			err = errors.Join(err, api.RebuildIndex(ctx))
			if rep.Seeded > 0 && syncPulls(ctx, st) {
				_, pullErr := malSync.Pull(ctx)
				err = errors.Join(err, pullErr)
			}
			return err
		},
	})
	importer.OnNewTitles = debounce(2*time.Minute, func() {
		if err := api.RebuildIndex(ctx); err != nil {
			log.Warn("rebuild match index", "err", err)
		}
	})
	scheduler.Add(jobs.Job{
		Name: "library-scan", Every: 30 * time.Minute,
		Run: api.ScanLibrary,
	})
	scheduler.Add(jobs.Job{
		Name: "airing-refresh", Every: 5 * time.Minute, OnStart: true,
		Run: upToDate.of(func(ctx context.Context) error {
			_, err := importer.Refresh(anilist.Background(ctx), 150)
			return err
		}),
	})
	if err := enricher.UseGroupTiers(ctx); err != nil {
		log.Warn("read the saved release group lists", "err", err)
	}
	scheduler.Start(ctx)

	go func() {
		if err := api.RebuildIndex(ctx); err != nil {
			log.Warn("match index unavailable", "err", err)
			return
		}
		if err := api.ScanLibrary(ctx); err != nil {
			log.Warn("library scan", "err", err)
		}
	}()
	go api.WarmRankings(anilist.Background(ctx))
	go api.KeepAwake(ctx, power.New(log))
	go api.AutoUpdate(ctx)

	srv := &http.Server{
		Handler:           writesFinish(api.Handler()),
		ReadHeaderTimeout: 10 * time.Second,
		IdleTimeout:       2 * time.Minute,
		BaseContext:       func(net.Listener) context.Context { return ctx },
	}
	binder := &binder{srv: srv, log: log, claimed: claim}
	secure := certs.New(filepath.Join(cfg.DataDir(), "certs"), server.PairingIP, log)
	if cert, key := cfg.TLSFiles(); cert != "" {
		if err := secure.UseFiles(cert, key); err != nil {
			log.Error("tls_cert / tls_key not usable", "cert", cert, "err", err)
			api.SetTLSProblem("The HTTPS certificate files named in config.toml can't be used. Check tls_cert and tls_key, then restart Yoru.")
		}
	}
	if problem := tlsProblem(cfg); problem != "" {
		log.Warn(problem)
		api.SetTLSProblem(problem)
	}
	binder.tls = secure.TLSConfig()
	api.SetCerts(secure)
	api.StartDuckDNS(ctx)
	rooms := tunnel.New(func() string { return cfg.Tool("cloudflared") }, log)
	defer rooms.Stop()
	api.SetTunnel(rooms)
	api.OnRebind(binder.bind)

	var ending atomic.Bool
	drained := make(chan struct{})
	go func() {
		defer close(drained)
		<-ctx.Done()
		os.Remove(cfg.RunningPath())
		wait := 5 * time.Second
		if ending.Load() {
			wait = time.Second
		}
		shutdown, cancel := context.WithTimeout(context.Background(), wait)
		defer cancel()
		binder.stop()
		if srv.Shutdown(shutdown) != nil {
			srv.Close()
		}
	}()

	allowed, _ := st.Setting(ctx, "access.lan")
	addr := server.ListenAddr(cfg.Addr, allowed)
	if err := binder.bind(addr); err != nil {
		if addr == cfg.Addr || allowed == "false" {
			return err
		}
		log.Warn("network access could not start; this computer only for now", "addr", addr, "err", err)
		if err := binder.bind(cfg.Addr); err != nil {
			return err
		}
		api.NetworkFailed()
	}
	start.serving = true
	if err := noteRunning(ctx, runtime.GOOS, cfg.RunningPath()); err != nil {
		log.Warn("the app can't tell a crash from an exit", "err", err)
	}
	if updater != nil {
		updater.Serving(ctx)
	}
	install.FirstStartDone()
	if err := tellMoved(ctx, st, install.MovedFrom(), cfg); err != nil {
		log.Warn("tell which folder is still needed", "err", err)
	}
	if exe != "" {
		if why := install.LeftOut(exe); why != "" {
			log.Warn("only the server was updated", "why", why)
			if err := tellAppLeftOut(ctx, st, why); err != nil {
				log.Warn("tell that the app was left out", "err", err)
			}
		}
		update.Cleanup(exe)
		if !cfg.Temporary() {
			if moved, err := shortcut.FollowMove(exe); err != nil {
				log.Warn("starting at sign-in still points to the old folder", "err", err)
			} else if moved {
				log.Info("Yoru moved; starting at sign-in follows it", "exe", exe)
			}
			if moved, err := shortcut.FollowMoveInStartMenu(exe); err != nil {
				log.Warn("the Start menu still points to the old folder", "err", err)
			} else if moved {
				log.Info("the Start menu entry follows Yoru", "exe", exe, "app", native.Here())
			}
		}
	}
	if len(api.PairingURLs()) > 0 {
		go api.LogFirewall(ctx)
	}
	for _, link := range api.PairingURLs() {
		if u, err := url.Parse(link); err == nil {
			u.RawQuery = ""
			log.Info("reachable on this network; pair a device from Settings > Phones and TVs", "url", u.String())
		}
	}

	icon, err := tray.Start(tray.Options{
		Tip:    "Yoru",
		Hidden: !windowWanted(),
		Open:   func() { face.show(ctx) },
		Play: func() tray.Item {
			if !native.Here() {
				return tray.Item{}
			}
			quick, cancel := context.WithTimeout(ctx, menuWaits)
			defer cancel()
			next, ok := nextUp(quick, st)
			if !ok {
				return tray.Item{}
			}
			return tray.Item{Label: next.label(), Do: func() { face.play(ctx, next) }}
		},
		Downloads: func() tray.Item {
			if !native.Here() {
				return tray.Item{}
			}
			return pauseItem(downloader.Paused(), func(paused bool) {
				if err := downloader.SetPaused(ctx, paused); err != nil {
					log.Warn("pause downloads from the tray", "err", err)
				}
			})
		},
		Exit: func() { leaver.leave(ctx, "exit chosen in the tray") },
		Ending: func() {
			log.Info("Windows is ending the session; stopping")
			ending.Store(true)
			cancel()
			saved := make(chan struct{})
			go func() {
				torrentEngine.Stop()
				close(saved)
			}()
			select {
			case <-saved:
			case <-time.After(3 * time.Second):
			}
			select {
			case <-stopped:
			case <-time.After(time.Second):
			}
		},
	})
	if err != nil {
		log.Warn("tray icon", "err", err)
	}
	defer icon.Close()
	switch {
	case !windowWanted():
	case !startedInTray() || icon == nil:
		go face.open(ctx)
	case err != nil:
		go func() {
			if !iconAppears(ctx, tray.Shown, 35*time.Second) && ctx.Err() == nil {
				face.open(ctx)
			}
		}()
	}

	<-ctx.Done()
	if !ending.Load() {
		face.close(false)
		playback.ClosePlayers(3 * time.Second)
	}
	<-drained
	if !ending.Load() {
		if !scheduler.Wait(5 * time.Second) {
			log.Warn("background jobs still running at exit")
		}
		window.Close()
	}
	return nil
}

type binder struct {
	srv *http.Server
	log *slog.Logger
	tls *tls.Config

	mu      sync.Mutex
	ln      net.Listener
	claimed net.Listener
	stopped bool
}

func (b *binder) stop() {
	b.mu.Lock()
	b.stopped = true
	ln := b.ln
	b.mu.Unlock()
	if ln != nil {
		ln.Close()
	}
}

func (b *binder) bind(addr string) error {
	ln := b.takeClaim(addr)
	if ln == nil {
		var err error
		if ln, err = net.Listen("tcp", addr); err != nil {
			b.mu.Lock()
			previous := b.ln
			b.mu.Unlock()
			if previous == nil {
				return err
			}
			previous.Close()
			if ln, err = net.Listen("tcp", addr); err != nil {
				back := previous.Addr().String()
				old, oldErr := net.Listen("tcp", back)
				if oldErr == nil {
					oldErr = b.serve(old, back)
				}
				if oldErr != nil {
					b.log.Error("listen on the previous address again", "addr", back, "err", oldErr)
				}
				return err
			}
		}
	}
	return b.serve(ln, addr)
}

func (b *binder) serve(ln net.Listener, addr string) error {
	if b.tls != nil {
		ln = server.DualListener(ln, b.tls)
	}

	b.mu.Lock()
	if b.stopped {
		b.mu.Unlock()
		ln.Close()
		return http.ErrServerClosed
	}
	previous := b.ln
	b.ln = ln
	b.mu.Unlock()

	if previous != nil {
		previous.Close()
	}

	b.log.Info("listening", "addr", "http://"+ln.Addr().String())
	go func() {
		if err := b.srv.Serve(ln); err != nil &&
			!errors.Is(err, net.ErrClosed) && !errors.Is(err, http.ErrServerClosed) {
			b.log.Error("serve", "addr", ln.Addr().String(), "err", err)
			time.Sleep(2 * time.Second)
			b.mu.Lock()
			current := b.ln == ln && !b.stopped
			b.mu.Unlock()
			if current {
				if err := b.bind(addr); err != nil {
					b.log.Error("listen again", "addr", addr, "err", err)
				}
			}
		}
	}()
	return nil
}

func (b *binder) takeClaim(addr string) net.Listener {
	b.mu.Lock()
	c := b.claimed
	b.claimed = nil
	b.mu.Unlock()
	if c == nil {
		return nil
	}
	if c.Addr().String() == addr {
		return c
	}
	c.Close()
	return nil
}

func relaunchSelf(exe string, cancel context.CancelFunc, log *slog.Logger) func() {
	if exe == "" {
		return nil
	}
	return func() {
		if err := update.RelaunchSelf(exe); err != nil {
			log.Error("restart Yoru", "err", err)
			return
		}
		cancel()
	}
}

var endsWithThePage = map[string]bool{"/api/play": true, "/api/stream/open": true, "/api/setup/pick": true}

func writesFinish(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodGet && r.Method != http.MethodHead && !endsWithThePage[r.URL.Path] {
			r = r.WithContext(context.WithoutCancel(r.Context()))
		}
		next.ServeHTTP(w, r)
	})
}

func askToShow(base string) bool {
	config.AllowForeground()
	client := http.Client{Timeout: 3 * time.Second}
	res, err := client.Post(strings.TrimSuffix(base, "/")+"/api/app/show", "application/json", nil)
	if err != nil {
		return false
	}
	res.Body.Close()
	return res.StatusCode == http.StatusNoContent
}

func yoruAnswers(base string) string {
	client := http.Client{Timeout: 2 * time.Second}
	res, err := client.Get(strings.TrimSuffix(base, "/") + "/api/health")
	if err != nil {
		return ""
	}
	defer res.Body.Close()
	var body struct {
		Version string `json:"version"`
	}
	if res.StatusCode != http.StatusOK || json.NewDecoder(res.Body).Decode(&body) != nil {
		return ""
	}
	return body.Version
}

var lockFile = proc.Lock

func lockCache(dir string, wait time.Duration, log *slog.Logger) (func(), error) {
	path := filepath.Join(dir, torrent.CacheLockName)
	f, err := os.OpenFile(path, os.O_CREATE|os.O_RDWR, 0o644)
	if err != nil {
		return func() {}, nil
	}
	f.Close()
	deadline := time.Now().Add(wait)
	for {
		unlock, err := lockFile(path)
		if err == nil {
			return unlock, nil
		}
		if !errors.Is(err, proc.ErrHeld) {
			log.Warn("this drive can't lock the cache folder; starting without the lock", "path", dir, "err", err)
			return func() {}, nil
		}
		if !time.Now().Before(deadline) {
			return nil, fmt.Errorf("another Yoru is using the cache folder %s", dir)
		}
		time.Sleep(250 * time.Millisecond)
	}
}

func warnSlowDisk(log *slog.Logger, dirs ...string) {
	seen := map[string]bool{}
	for _, dir := range dirs {
		if dir == "" {
			continue
		}
		root := filepath.VolumeName(dir)
		if seen[root] {
			continue
		}
		seen[root] = true

		if d := proc.DriveOf(dir); d.Slow {
			log.Warn("Yoru is running from a slow disk; downloads and playback will be slow",
				"path", dir, "disk", d.Kind,
				"fix", "move the Yoru folder to an internal drive")
		}
	}
}
