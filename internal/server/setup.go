package server

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"io/fs"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"slices"
	"strings"
	"time"

	"yoru/internal/config"
	"yoru/internal/db"
	"yoru/internal/deps"
	"yoru/internal/indexer"
	"yoru/internal/player"
	"yoru/internal/proc"
	"yoru/internal/torrent"
	"yoru/internal/transcode"
)

type Component struct {
	Name     string `json:"name"`
	Label    string `json:"label"`
	Purpose  string `json:"purpose"`
	Size     string `json:"size"`
	Required bool   `json:"required"`
	Role     string `json:"role,omitempty"`
	Present  bool   `json:"present"`
	Version  string `json:"version,omitempty"`
	Latest   string `json:"latest,omitempty"`
	Needs    string `json:"needs,omitempty"`
	Manual   string `json:"manual,omitempty"`
	System   bool   `json:"system,omitempty"`
	Problem  string `json:"problem,omitempty"`
}

func (s *Server) setup(w http.ResponseWriter, r *http.Request) {
	versions := s.installedVersions()
	ffmpeg, ffprobe := s.hasBinary("ffmpeg"), s.hasBinary("ffprobe")

	components := []Component{
		{
			Name: "engine", Label: "Torrent engine",
			Purpose:  "Built into Yoru: streams and downloads episodes. Nothing to install.",
			Required: true,
			Present:  true,
			Version:  "built in",
			Problem:  readOnlyEpisodes(s.cfg.CacheDir),
		},
		{
			Name: "ffmpeg", Label: "Transcoder",
			Purpose: "ffmpeg and ffprobe. Prepares every episode for the built-in player: in a " +
				"browser, on a phone or on a TV. Not needed if you only play in mpv or VLC.",
			Size:    ffmpegSize(runtime.GOOS),
			Role:    "Needed for the built-in player",
			Present: ffmpeg && ffprobe,
			Problem: halfTranscoder(ffmpeg, ffprobe),
			Version: versions["ffmpeg"],
		},
		{
			Name: "mpv", Label: "Desktop player",
			Purpose: "Optional external player. Better performance than a browser, " +
				"but desktop only.",
			Size:    "33 MB",
			Present: s.hasBinary("mpv"),
			Version: versions["mpv"],
		},
		{
			Name: "anime4k", Label: "Anime4K for mpv",
			Purpose: "A sharper picture in the desktop player (mpv) only. The built-in player's Anime4K " +
				"is part of Yoru and needs no download.",
			Size:    "1 MB",
			Present: s.hasShaders(),
			Version: versions["anime4k"],
			Needs:   "mpv",
		},
		{
			Name: "flyhigh", Label: "Smooth motion",
			Purpose: "FlyHigh frame generation for the built-in player: frames between the episode's own, made " +
				"on the watching device's graphics card. Turned on per device from the player.",
			Size:    "4 MB",
			Present: s.hasFlyHigh(),
			Version: versions["flyhigh"],
		},
		{
			Name: "cloudflared", Label: "Watch together",
			Purpose: "Only needed to host a watch-together room: friends anywhere reach yours through " +
				"Cloudflare's tunnel. Joining a friend's room needs nothing. Runs only while your room is open.",
			Size:    "52 MB",
			Present: s.hasBinary("cloudflared"),
			Version: versions["cloudflared"],
		},
	}

	if exe, err := os.Executable(); err == nil && deps.AppParts() && config.HasDesktop(exe) {
		components = append(components, s.appParts(versions)...)
	}

	for i := range components {
		if !components[i].Present {
			continue
		}
		switch name := components[i].Name; name {
		case "ffmpeg":
			s.describeSystemFFmpeg(r.Context(), &components[i])
		case "mpv", "cloudflared":
			components[i].System = !torrent.Within(s.cfg.BinDir, s.cfg.Tool(name))
		}
	}
	for i := range components {
		if !components[i].Present {
			components[i].Manual = deps.ManualCommand(components[i].Name)
		}
	}
	if s.deps != nil {
		for i := range components {
			if !components[i].Present || components[i].System || !deps.Known(components[i].Name) {
				continue
			}
			components[i].Latest = s.deps.LatestKnown(components[i].Name)
			go s.refreshLatest(components[i].Name)
		}
	}

	cache, _ := s.store.SettingInt(r.Context(), "cache.budget_bytes")

	roots, _ := s.scannerRoots(r)
	if roots == nil {
		roots = []string{}
	}

	ready := true
	for _, c := range components {
		if c.Required && !c.Present {
			ready = false
		}
	}

	usable, bad := 0, []string{}
	sites, _, _ := LoadSites(r.Context(), s.store, s.cfg)
	for _, site := range sites {
		if _, err := indexer.Build(site.Type, site.URL, site.Adult); err != nil {
			bad = append(bad, err.Error())
		} else {
			usable++
		}
	}

	vlc := player.ResolveVLC(s.cfg.VLCPath())
	vlcUpscale, vlcHDR := player.VLCDriverVideo(vlc)
	body := map[string]any{
		"components":     components,
		"ready":          ready,
		"indexers":       usable,
		"badIndexers":    bad,
		"defaultDataDir": config.DefaultDataDir(),
		"configPath":     s.cfg.ConfigPath(),
		"dataDir":        s.cfg.DataDir(),
		"strayConfig":    s.cfg.StrayConfig(),
		"unknownConfig":  s.cfg.UnknownKeys(),
		"vlc":            vlc,
		"vlcUpscale":     vlcUpscale,
		"vlcHDR":         vlcHDR,
		"gpuVideo":       player.GPUVideoHere(),
		"temporary":      s.cfg.Temporary(),
		"synced":         s.cfg.Synced(),
		"tlsProblem":     s.tlsProblem,
		"binDir":         s.cfg.BinDir,
		"cacheDir":       s.cfg.CacheDir,
		"cacheBudget":    cache,
		"libraryPaths":   roots,
		"libraryFolders": len(roots),
		"progress":       []any{},
	}
	if s.deps != nil {
		body["progress"] = withoutSolved(s.deps.Status(), components)
	}
	if s.streams != nil {
		body["encoder"], body["toneMapper"] = s.streams.Converter()
		body["formats"] = s.streams.NewerFormats()
		body["encoderResting"] = s.streams.Resting()
	}
	if !fromHost(r) {
		for _, key := range []string{"defaultDataDir", "configPath", "dataDir", "strayConfig", "tlsProblem", "binDir", "cacheDir"} {
			body[key] = ""
		}
		if body["vlc"] != "" {
			body["vlc"] = "installed"
		}
		body["unknownConfig"] = []string{}
		body["libraryPaths"] = []string{}
	}
	send(w, http.StatusOK, body)
}

func withoutSolved(progress []deps.Progress, components []Component) []deps.Progress {
	return slices.DeleteFunc(progress, func(p deps.Progress) bool {
		return p.Stage == deps.StageFailed && slices.ContainsFunc(components, func(c Component) bool {
			return c.Name == p.Component && c.Present && (c.Latest == "" || c.Latest == c.Version)
		})
	})
}

var (
	openFolder = config.OpenFolder
	revealFile = config.Reveal
	pickFolder = config.PickFolder
	canPick    = config.CanPick
)

func (s *Server) pickStatus(w http.ResponseWriter, r *http.Request) {
	send(w, http.StatusOK, map[string]any{"available": fromHost(r) && canPick()})
}

func (s *Server) pick(w http.ResponseWriter, r *http.Request) {
	var body struct {
		Title string `json:"title"`
		Start string `json:"start"`
	}
	if !decode(w, r, &body) {
		return
	}
	path, err := pickFolder(r.Context(), body.Title, body.Start)
	switch {
	case errors.Is(err, config.ErrPickCancelled):
		send(w, http.StatusOK, map[string]any{"cancelled": true})
	case errors.Is(err, config.ErrPickBusy):
		send(w, http.StatusConflict, map[string]any{"error": "A folder window is already open."})
	case errors.Is(err, config.ErrNoPicker):
		send(w, http.StatusNotImplemented, map[string]any{"error": "Type the folder instead: this computer has no folder window Yoru can open."})
	case err != nil:
		s.fail(w, "pick a folder", err)
	default:
		send(w, http.StatusOK, map[string]any{"path": path})
	}
}

func (s *Server) showFolder(w http.ResponseWriter, r *http.Request) {
	var body struct {
		Which string `json:"which"`
		Path  string `json:"path"`
	}
	if !decode(w, r, &body) {
		return
	}
	folders := map[string]string{"data": s.cfg.DataDir(), "cache": s.cfg.CacheDir, "bin": s.cfg.BinDir}
	if body.Which == "library" && s.scanner != nil {
		if roots, err := s.scanner.Roots(r.Context()); err == nil && slices.Contains(roots, body.Path) {
			if err := openFolder(body.Path); err != nil {
				s.fail(w, "open the folder", err)
				return
			}
			w.WriteHeader(http.StatusNoContent)
			return
		}
	}
	var err error
	switch path, ok := folders[body.Which]; {
	case body.Which == "config":
		err = revealFile(s.cfg.ConfigPath())
	case !ok || path == "":
		send(w, http.StatusBadRequest, map[string]any{"error": "unknown folder"})
		return
	case body.Which == "cache" && s.cache != nil && s.cache.Away():
		send(w, http.StatusServiceUnavailable, map[string]any{"error": episodesAway})
		return
	default:
		if err = os.MkdirAll(path, 0o755); err == nil {
			err = openFolder(path)
		}
	}
	if err != nil {
		s.fail(w, "open the folder", err)
		return
	}
	w.WriteHeader(http.StatusNoContent)
}

func (s *Server) setDataDir(w http.ResponseWriter, r *http.Request) {
	var body struct {
		Path        string `json:"path"`
		UseExisting bool   `json:"useExisting"`
	}
	if !decode(w, r, &body) {
		return
	}
	path := strings.TrimSpace(body.Path)
	if slices.Contains(strings.FieldsFunc(path, func(c rune) bool { return c == '/' || c == '\\' }), "..") {
		send(w, http.StatusBadRequest, map[string]any{"error": "Choose the folder by its full path, without \"..\"."})
		return
	}
	dir := s.cfg.ResolveDataDir(path)
	if s.cfg.InDownloads(dir) {
		send(w, http.StatusBadRequest, map[string]any{"error": "That folder is inside the episodes folder. Pick one outside it."})
		return
	}
	if sameDir(dir, s.cfg.DataDir()) {
		send(w, http.StatusOK, map[string]any{"dataDir": dir, "copied": false, "restart": false, "same": true})
		return
	}
	if pending := s.movedTo.Load(); pending != nil && *pending != "" && sameDir(filepath.Dir(*pending), dir) {
		send(w, http.StatusOK, map[string]any{"dataDir": dir, "copied": true, "restart": s.relaunch != nil})
		return
	}
	existing := ""
	if p := filepath.Join(dir, config.Name+".db"); fileExists(p) {
		existing = p
	}
	if info, err := os.Stat(existing); existing != "" && err == nil && !body.UseExisting {
		send(w, http.StatusConflict, map[string]any{
			"error":    "that folder already holds a Yoru database",
			"existing": true,
			"modified": info.ModTime().Unix(),
		})
		return
	}
	if err := os.MkdirAll(dir, 0o755); err != nil {
		s.log.Warn("create data folder", "err", err)
		send(w, http.StatusBadRequest, map[string]any{"error": "Yoru can't make that folder. Check the path, and that the drive is connected and allows new folders."})
		return
	}
	probe, err := os.CreateTemp(dir, ".yoru-*")
	if err != nil {
		s.log.Warn("write in the data folder", "err", err)
		send(w, http.StatusBadRequest, map[string]any{"error": "Yoru can't write in that folder. Choose another one."})
		return
	}
	probe.Close()
	os.Remove(probe.Name())

	unlock, err := proc.Lock(filepath.Join(dir, config.Name+".lock"))
	if err != nil {
		send(w, http.StatusConflict, map[string]any{"error": "Another Yoru is using that folder."})
		return
	}
	target := filepath.Join(dir, config.Name+".db")
	copied := false
	if existing == "" && fileExists(s.cfg.DatabasePath()) {
		tmp := target + ".last"
		os.Remove(tmp)
		err := s.store.SnapshotTo(r.Context(), tmp)
		if err == nil {
			err = os.Rename(tmp, target)
		}
		if err != nil {
			os.Remove(tmp)
			unlock()
			s.log.Error("copy database", "err", err)
			send(w, http.StatusInsufficientStorage, map[string]any{"error": "Yoru couldn't copy your history there. Check that the drive has enough free space."})
			return
		}
		copied = true
	}
	if existing != "" {
		if err := db.CheckBackup(existing); err != nil {
			unlock()
			s.log.Warn("the history in the chosen folder", "err", err)
			why := "The Yoru history in that folder comes from a newer Yoru. Update Yoru first."
			if errors.Is(err, db.ErrNotBackup) {
				why = "The Yoru history in that folder is damaged, so Yoru can't use it."
			}
			send(w, http.StatusBadRequest, map[string]any{"error": why})
			return
		}
		if err := db.NotePrevious(existing, s.cfg.DatabasePath()); err != nil {
			s.log.Warn("tell the other database where this one is", "err", err)
		}
	}
	if err := s.cfg.SetDataDir(path); err != nil {
		if copied {
			os.Remove(target)
		}
		unlock()
		s.log.Error("write config", "err", err)
		send(w, http.StatusInternalServerError, map[string]any{"error": "Yoru can't change its settings file, so nothing was moved. " +
			"If Yoru is in Program Files, move Yoru to another folder first."})
		return
	}
	moving := ""
	if copied {
		moving = target
	} else {
		unlock()
		unlock = nil
	}
	s.holdMove(unlock)
	s.movedTo.Store(&moving)
	if s.relaunch != nil {
		go func() {
			time.Sleep(time.Second)
			s.relaunch()
		}()
	}
	send(w, http.StatusOK, map[string]any{"dataDir": dir, "copied": copied, "restart": s.relaunch != nil})
}

func (s *Server) holdMove(unlock func()) {
	s.moveMu.Lock()
	defer s.moveMu.Unlock()
	if s.moveLock != nil {
		s.moveLock()
	}
	s.moveLock = unlock
}

func (s *Server) FinishMove(ctx context.Context) {
	defer s.holdMove(nil)
	target := s.movedTo.Swap(nil)
	if target == nil || *target == "" {
		return
	}
	tmp := *target + ".last"
	os.Remove(tmp)
	err := s.store.FinalSnapshotTo(ctx, tmp)
	if err == nil {
		err = os.Rename(tmp, *target)
	}
	if err != nil {
		os.Remove(tmp)
		s.log.Warn("bring the moved database up to date; it holds what was there when the folder was chosen", "err", err)
	}
	for _, name := range []string{"subtitles", "certs"} {
		if err := copyMissing(filepath.Join(s.cfg.DataDir(), name), filepath.Join(filepath.Dir(*target), name)); err != nil {
			s.log.Warn("copy to the new data folder", "folder", name, "err", err)
		}
	}
	look := filepath.Join("window", "Default", "Local Storage")
	kept := filepath.Join(filepath.Dir(*target), look)
	if _, err := os.Stat(kept); !errors.Is(err, fs.ErrNotExist) {
		return
	}
	if err := copyMissing(filepath.Join(s.cfg.DataDir(), look), kept); err != nil {
		os.RemoveAll(kept)
		s.log.Warn("copy the window's own settings to the new data folder", "err", err)
	}
}

func sameDir(a, b string) bool {
	if a == b {
		return true
	}
	one, err := os.Stat(a)
	if err != nil {
		return false
	}
	other, err := os.Stat(b)
	return err == nil && os.SameFile(one, other)
}

func copyMissing(from, to string) error {
	if torrent.Within(from, to) {
		return nil
	}
	return filepath.WalkDir(from, func(path string, entry fs.DirEntry, err error) error {
		if errors.Is(err, fs.ErrNotExist) {
			return nil
		}
		if err != nil {
			return err
		}
		rel, err := filepath.Rel(from, path)
		if err != nil {
			return err
		}
		dest := filepath.Join(to, rel)
		if entry.IsDir() {
			if entry.Name() == "locks" {
				return filepath.SkipDir
			}
			return os.MkdirAll(dest, 0o700)
		}
		if _, err := os.Lstat(dest); err == nil || !entry.Type().IsRegular() {
			return nil
		}
		body, err := os.ReadFile(path)
		if err != nil {
			return err
		}
		return writeFileAtomic(dest, body)
	})
}

func fileExists(path string) bool {
	info, err := os.Stat(path)
	return err == nil && !info.IsDir()
}

func ffmpegSize(goos string) string {
	if goos == "linux" {
		return "40 MB"
	}
	return "72 MB"
}

const latestRetry = 10 * time.Minute

func (s *Server) refreshLatest(name string) {
	s.latestMu.Lock()
	if s.latestJobs == nil {
		s.latestJobs = map[string]time.Time{}
	}
	if at, running := s.latestJobs[name]; running && time.Since(at) < latestRetry {
		s.latestMu.Unlock()
		return
	}
	s.latestJobs[name] = time.Now()
	s.latestMu.Unlock()

	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
	defer cancel()
	if _, err := s.deps.Latest(ctx, name); err != nil {
		s.log.Debug("latest version", "component", name, "err", err)
	}
}

func (s *Server) installComponent(w http.ResponseWriter, r *http.Request) {
	if s.deps == nil {
		send(w, http.StatusServiceUnavailable, map[string]any{
			"error": "installer unavailable",
		})
		return
	}

	name := r.PathValue("name")
	if !deps.Known(name) {
		send(w, http.StatusNotFound, map[string]any{"error": "unknown component"})
		return
	}
	if err := s.deps.Install(name); err != nil {
		s.fail(w, "install component", err)
		return
	}
	send(w, http.StatusAccepted, map[string]any{"installing": name})
}

type systemTool struct {
	modTime   time.Time
	version   string
	canEncode bool
}

func (s *Server) describeSystemFFmpeg(ctx context.Context, c *Component) {
	path := s.cfg.Tool("ffmpeg")
	bundled := torrent.Within(s.cfg.BinDir, path)
	if bundled && c.Version != "" {
		return
	}
	info, err := os.Stat(path)
	if err != nil {
		return
	}
	s.systemMu.Lock()
	t, ok := s.systemFF[path]
	s.systemMu.Unlock()
	if !ok || !t.modTime.Equal(info.ModTime()) {
		probe, cancel := context.WithTimeout(context.WithoutCancel(ctx), time.Minute)
		t = systemTool{modTime: info.ModTime(), version: transcode.Version(probe, path)}
		if !bundled {
			t.canEncode = transcode.CanEncode(probe, path)
		}
		cancel()
		s.systemMu.Lock()
		if s.systemFF == nil {
			s.systemFF = map[string]systemTool{}
		}
		s.systemFF[path] = t
		s.systemMu.Unlock()
	}
	if bundled {
		c.Version, _, _ = strings.Cut(t.version, "-")
		return
	}
	c.System = true
	c.Version = t.version
	if !t.canEncode {
		c.Present = false
		c.Problem = "The ffmpeg on this system cannot encode H.264 (no libx264, no working hardware encoder)."
	}
}

func (s *Server) appParts(versions map[string]string) []Component {
	own := holdsAll(s.cfg.BinDir, deps.PlayerFiles)
	system := !own && slices.ContainsFunc(filepath.SplitList(os.Getenv("PATH")), func(dir string) bool {
		return holdsAll(dir, deps.PlayerFiles)
	})
	player := Component{
		Name: "player", Label: "Yoru's player",
		Purpose: "FFmpeg's libraries. Yoru's own player opens every episode with them, with no conversion.",
		Size:    "85 MB",
		Role:    "Needed for Yoru's own player",
		Present: own || system,
		System:  system,
	}
	if own {
		player.Version = versions["player"]
	}
	return []Component{player, {
		Name: "motion", Label: "Smooth motion in Yoru's player",
		Purpose: "FlyHigh frame generation for Yoru's own player: frames between the episode's own, made on this " +
			"computer's graphics card.",
		Size:    "30 MB",
		Present: holdsAll(filepath.Join(s.cfg.BinDir, deps.MotionDir), deps.MotionFiles),
		Version: versions["motion"],
	}}
}

func holdsAll(dir string, files []string) bool {
	return filepath.IsAbs(dir) && !slices.ContainsFunc(files, func(name string) bool {
		return !fileExists(filepath.Join(dir, name))
	})
}

func (s *Server) hasBinary(name string) bool {
	info, err := os.Stat(s.cfg.Path(config.ExeName(name)))
	if err == nil && !info.IsDir() && info.Size() > 0 {
		return true
	}
	_, err = exec.LookPath(config.ExeName(name))
	return err == nil
}

func readOnlyEpisodes(dir string) string {
	if info, err := os.Stat(dir); err != nil || !info.IsDir() {
		return ""
	}
	f, err := os.OpenFile(filepath.Join(dir, torrent.CacheLockName), os.O_CREATE|os.O_RDWR, 0o644)
	if err != nil {
		return "Yoru can't write in the episodes folder, so nothing can play or download. Give Yoru permission to write there, or choose another folder for episodes."
	}
	f.Close()
	return ""
}

func halfTranscoder(ffmpeg, ffprobe bool) string {
	switch {
	case ffmpeg && !ffprobe:
		return "ffmpeg is on this system but ffprobe is not; Yoru needs both. Install fetches a matching pair."
	case ffprobe && !ffmpeg:
		return "ffprobe is on this system but ffmpeg is not; Yoru needs both. Install fetches a matching pair."
	}
	return ""
}

func (s *Server) hasShaders() bool {
	matches, err := fs.Glob(os.DirFS(filepath.Join(s.cfg.BinDir, "shaders")), "*.glsl")
	return err == nil && len(matches) > 10
}

func (s *Server) scannerRoots(r *http.Request) ([]string, error) {
	if s.scanner == nil {
		return nil, nil
	}
	return s.scanner.Roots(r.Context())
}

func (s *Server) installedVersions() map[string]string {
	out := map[string]string{}

	raw, err := os.ReadFile(filepath.Join(s.cfg.BinDir, "versions.json"))
	if err != nil {
		return out
	}
	raw = bytes.TrimPrefix(raw, []byte("\xef\xbb\xbf"))
	if err := json.Unmarshal(raw, &out); err != nil {
		return map[string]string{}
	}
	return out
}
