package server

import (
	"context"
	"net/http"
	"path/filepath"
	"slices"

	"yoru/internal/deps"
)

func (s *Server) hasFlyHigh() bool {
	if s.cfg.BinDir == "" {
		return false
	}
	for _, f := range deps.FlyHighFiles {
		if !fileExists(filepath.Join(s.cfg.BinDir, deps.FlyHighDir, f)) {
			return false
		}
	}
	return true
}

var pinnedTools = map[string]string{
	"flyhigh": deps.FlyHighVersion, "motion": deps.FlyHighVersion, "cloudflared": deps.CloudflaredVersion,
}

func (s *Server) refreshPinned() {
	if s.deps == nil || s.cfg.BinDir == "" {
		return
	}
	for _, name := range offPin(s.installedVersions()) {
		if err := s.deps.Install(name); err != nil {
			s.log.Warn("update a pinned tool", "name", name, "to", pinnedTools[name], "err", err)
		}
	}
}

func (s *Server) getAppParts(ctx context.Context) {
	if s.deps == nil || s.cfg.BinDir == "" || !deps.AppParts() || !s.desktop.Here() {
		return
	}
	for _, name := range s.missingParts(ctx) {
		if err := s.deps.Install(name); err != nil {
			s.log.Warn("get a part of Yoru's player", "name", name, "err", err)
		}
	}
}

func (s *Server) missingParts(ctx context.Context) (names []string) {
	versions := s.installedVersions()
	wanted := map[string]func() bool{
		"player": func() bool { return s.isSetUp(ctx) },
		"motion": func() bool {
			prefs, err := s.store.Prefs(ctx, 0)
			return versions["flyhigh"] != "" || err == nil && prefs.Bool("playback.smooth")
		},
	}
	for _, part := range s.appParts(versions) {
		if versions[part.Name] == "" && !part.Present && wanted[part.Name]() {
			names = append(names, part.Name)
		}
	}
	return names
}

func (s *Server) isSetUp(ctx context.Context) bool {
	if sites, _, _ := LoadSites(ctx, s.store, s.cfg); len(sites) > 0 {
		return true
	}
	if s.scanner == nil {
		return false
	}
	roots, err := s.scanner.Roots(ctx)
	return err == nil && len(roots) > 0
}

func offPin(installed map[string]string) (names []string) {
	for name, want := range pinnedTools {
		if v := installed[name]; v != "" && v != want {
			names = append(names, name)
		}
	}
	return names
}

func (s *Server) smoothProgress() *deps.Progress {
	if s.deps == nil {
		return nil
	}
	for _, p := range s.deps.Status() {
		if p.Component == "flyhigh" {
			return &p
		}
	}
	return nil
}

func (s *Server) smoothReady() bool {
	if p := s.smoothProgress(); p != nil && p.Stage != deps.StageDone && p.Stage != deps.StageFailed {
		return false
	}
	return s.hasFlyHigh() && s.installedVersions()["flyhigh"] == deps.FlyHighVersion
}

func (s *Server) smoothStatus(w http.ResponseWriter, r *http.Request) {
	body := map[string]any{
		"ready":      s.smoothReady(),
		"version":    s.installedVersions()["flyhigh"],
		"wanted":     deps.FlyHighVersion,
		"canInstall": fromHost(r) && s.deps != nil,
	}
	if p := s.smoothProgress(); p != nil {
		body["progress"] = p
	}
	send(w, http.StatusOK, body)
}

var smoothTypes = map[string]string{
	".js":   "text/javascript; charset=utf-8",
	".wasm": "application/wasm",
	".json": "application/json",
	".bin":  "application/x-flyhigh-weights",
}

var smoothAliases = map[string]string{"flyhighfg.weights": "flyhighfg.bin"}

func (s *Server) smoothFile(w http.ResponseWriter, r *http.Request) {
	name := r.PathValue("file")
	if real, ok := smoothAliases[name]; ok {
		name = real
	}
	if !slices.Contains(deps.FlyHighFiles, name) {
		send(w, http.StatusNotFound, map[string]any{"error": "not a smooth motion file"})
		return
	}
	if !s.smoothReady() {
		send(w, http.StatusNotFound, map[string]any{"error": "smooth motion is not installed on the PC"})
		return
	}
	path := filepath.Join(s.cfg.BinDir, deps.FlyHighDir, name)
	w.Header().Set("Content-Type", smoothTypes[filepath.Ext(name)])
	w.Header().Set("Cache-Control", "no-cache")
	http.ServeFile(w, r, path)
}
