package server

import (
	"context"
	"encoding/json"
	"errors"
	"io/fs"
	"net/http"
	"os"
	"path/filepath"
	"runtime"
	"slices"
	"strconv"
	"strings"
	"time"

	"yoru/internal/config"
	"yoru/internal/library"
	"yoru/internal/store"
	"yoru/internal/torrent"
)

func (s *Server) localStats(w http.ResponseWriter, r *http.Request) {
	stats, err := s.store.LocalStats(r.Context())
	if err != nil {
		s.fail(w, "local stats", err)
		return
	}

	roots, err := s.scannerRoots(r)
	if err != nil {
		s.log.Error("library roots", "err", err)
		send(w, http.StatusBadGateway, map[string]any{"error": "Your library folders couldn't be read. Try again."})
		return
	}
	last := s.lastScan()
	if !fromHost(r) {
		roots, last = folderNames(roots), withoutPaths(last)
	}
	ix := s.index.get()
	send(w, http.StatusOK, map[string]any{
		"stats":         stats,
		"roots":         roots,
		"lastScan":      last,
		"scanning":      s.scanning.Load(),
		"titlesPending": len(roots) > 0 && (ix == nil || ix.Len() == 0),
	})
}

func folderName(path string) string {
	if name := filepath.Base(path); name != string(filepath.Separator) {
		return name
	}
	return path
}

func folderNames(paths []string) []string {
	var names []string
	for _, p := range paths {
		names = append(names, folderName(p))
	}
	return names
}

func withoutPaths(last *library.ScanReport) *library.ScanReport {
	if last == nil {
		return nil
	}
	out := *last
	out.Roots, out.Errors = folderNames(last.Roots), slices.Clone(last.Errors)
	for i := range out.Errors {
		for _, root := range last.Roots {
			if real, err := filepath.EvalSymlinks(root); err == nil {
				out.Errors[i] = strings.ReplaceAll(out.Errors[i], real, folderName(root))
			}
			out.Errors[i] = strings.ReplaceAll(out.Errors[i], root, folderName(root))
		}
	}
	return &out
}

func (s *Server) localFiles(w http.ResponseWriter, r *http.Request) {
	q := r.URL.Query()
	animeID, _ := strconv.Atoi(q.Get("anime"))

	page, err := s.store.LocalFilesView(r.Context(), animeID,
		q.Get("unmatched") == "true", q.Get("missing") == "true", store.ParsePaging(q, 60, 200))
	if err != nil {
		s.fail(w, "local files", err)
		return
	}
	if !fromHost(r) {
		for i := range page.Items {
			page.Items[i].Path = filepath.Base(page.Items[i].Path)
		}
	}
	send(w, http.StatusOK, page)
}

func (s *Server) localScan(w http.ResponseWriter, r *http.Request) {
	roots, err := s.scanner.Roots(r.Context())
	if err != nil {
		s.fail(w, "library roots", err)
		return
	}
	if len(roots) == 0 {
		send(w, http.StatusPreconditionFailed, map[string]any{
			"error": "no directories configured; set library.paths first",
		})
		return
	}
	status := "queued"
	if s.claimScan() {
		status = "started"
		go func() {
			ctx, cancel := context.WithTimeout(context.Background(), time.Hour)
			defer cancel()
			if err := s.runScan(ctx); err != nil {
				s.log.Error("library scan", "err", err)
			}
		}()
	}

	if !fromHost(r) {
		roots = folderNames(roots)
	}
	send(w, http.StatusAccepted, map[string]any{"status": status, "roots": roots})
}

func (s *Server) ScanLibrary(ctx context.Context) error {
	if !s.claimScan() {
		return nil
	}
	return s.runScan(ctx)
}

func (s *Server) claimScan() bool {
	for !s.scanning.CompareAndSwap(false, true) {
		s.rescan.Store(true)
		if s.scanning.Load() {
			return false
		}
	}
	return true
}

func (s *Server) runScan(ctx context.Context) error {
	for {
		s.rescan.Store(false)
		ix, err := s.scanIndex(ctx)
		if err == nil {
			_, err = s.scanner.Scan(ctx, ix)
		}
		s.scanning.Store(false)
		if err != nil || !s.rescan.Load() || !s.scanning.CompareAndSwap(false, true) {
			return err
		}
	}
}

func (s *Server) lastScan() *library.ScanReport {
	if s.scanner == nil {
		return nil
	}
	return s.scanner.LastReport()
}

func (s *Server) setLibraryPaths(w http.ResponseWriter, r *http.Request) {
	var body struct {
		Paths []string `json:"paths"`
	}
	if !decode(w, r, &body) {
		return
	}

	var current []string
	if s.scanner != nil {
		current, _ = s.scanner.Roots(r.Context())
	}
	clean := make([]string, 0, len(body.Paths))
	problems := map[string]string{}
	for _, p := range body.Paths {
		if p == "" {
			continue
		}
		if kept := filepath.Clean(p); slices.Contains(current, kept) {
			if !slices.ContainsFunc(clean, func(c string) bool { return sameFolder(c, kept) }) {
				clean = append(clean, kept)
			}
			continue
		}
		abs, err := filepath.Abs(config.ExpandHome(p))
		if err != nil {
			problems[p] = err.Error()
			continue
		}
		if slices.ContainsFunc(clean, func(c string) bool { return sameFolder(c, abs) }) {
			continue
		}
		if slices.Contains(current, abs) {
			clean = append(clean, abs)
			continue
		}
		info, err := os.Stat(abs)
		switch {
		case errors.Is(err, fs.ErrNotExist):
			problems[p] = "this folder doesn't exist"
		case err != nil:
			problems[p] = "Yoru can't open this folder"
		case !info.IsDir():
			problems[p] = "this is a file, not a folder"
		case s.cfg.CacheDir != "" && (torrent.Within(s.cfg.CacheDir, abs) || torrent.Within(abs, s.cfg.CacheDir)):
			problems[p] = "holds Yoru's own downloads; a library folder must be elsewhere"
		default:
			clean = append(clean, abs)
		}
	}
	if len(problems) > 0 {
		send(w, http.StatusBadRequest, map[string]any{"error": "unusable paths", "paths": problems})
		return
	}

	encoded, err := json.Marshal(clean)
	if err != nil {
		s.fail(w, "library paths", err)
		return
	}
	if err := s.store.SetSetting(r.Context(), "library.paths", string(encoded)); err != nil {
		s.fail(w, "library paths", err)
		return
	}
	roots := make([]string, 0, len(clean))
	linkAway := false
	for _, root := range clean {
		if real, err := filepath.EvalSymlinks(root); err == nil {
			root = real
		} else if info, err := os.Lstat(root); err == nil && info.Mode()&fs.ModeSymlink != 0 {
			linkAway = true
			if target, err := os.Readlink(root); err == nil {
				if !filepath.IsAbs(target) {
					target = filepath.Join(filepath.Dir(root), target)
				}
				roots = append(roots, target)
			}
		}
		roots = append(roots, root)
	}
	if linkAway {
		var gone []string
		for _, root := range current {
			if slices.Contains(clean, root) {
				continue
			}
			if real, err := filepath.EvalSymlinks(root); err == nil {
				root = real
			}
			gone = append(gone, root)
		}
		_, err = s.store.SweepRemoved(r.Context(), gone, roots)
	} else {
		_, err = s.store.SweepOutside(r.Context(), roots)
	}
	if err != nil {
		s.log.Warn("retire files outside the library", "err", err)
	}
	s.scanSoon()
	send(w, http.StatusOK, map[string]any{"paths": clean})
}

func (s *Server) scanSoon() {
	if s.scanner == nil {
		return
	}
	go func() {
		ctx, cancel := context.WithTimeout(context.Background(), time.Hour)
		defer cancel()
		if err := s.ScanLibrary(ctx); err != nil {
			s.log.Warn("library scan", "err", err)
		}
	}()
}

func (s *Server) forgetMissing(w http.ResponseWriter, r *http.Request) {
	n, err := s.store.ForgetMissing(r.Context())
	if err != nil {
		s.fail(w, "forget missing", err)
		return
	}
	send(w, http.StatusOK, map[string]any{"forgotten": n})
}

func (s *Server) assignLocalFile(w http.ResponseWriter, r *http.Request) {
	var body struct {
		ID         int      `json:"id"`
		AnimeID    int      `json:"animeId"`
		Episode    int      `json:"episode"`
		Confidence *float64 `json:"confidence"`
	}
	if !decode(w, r, &body) {
		return
	}
	if body.ID <= 0 {
		send(w, http.StatusBadRequest, map[string]any{"error": "id is required"})
		return
	}

	if body.AnimeID != 0 {
		if err := s.store.EnsureAnime(r.Context(), body.AnimeID); err != nil {
			s.fail(w, "ensure anime", err)
			return
		}
	}
	var err error
	if body.Confidence == nil {
		err = s.store.AssignLocalFile(r.Context(), body.ID, body.AnimeID, body.Episode)
	} else {
		err = s.store.PutBackLocalMatch(r.Context(), body.ID, body.AnimeID, body.Episode, *body.Confidence)
	}
	if err != nil {
		s.fail(w, "assign local file", err)
		return
	}
	send(w, http.StatusOK, map[string]any{"id": body.ID, "animeId": body.AnimeID, "episode": body.Episode})
}

func (s *Server) localFolder(w http.ResponseWriter, r *http.Request) {
	id, _ := strconv.Atoi(r.PathValue("id"))
	animeID, _ := strconv.Atoi(r.URL.Query().Get("anime"))
	episode, _ := strconv.Atoi(r.URL.Query().Get("episode"))
	if animeID == 0 || episode < 1 {
		send(w, http.StatusBadRequest, map[string]any{"error": "Pick a show and an episode first."})
		return
	}
	found, err := library.MatchFolder(r.Context(), s.store, id, animeID, episode)
	if err != nil {
		s.fail(w, "local folder", err)
		return
	}
	send(w, http.StatusOK, found)
}

func (s *Server) assignLocalFolder(w http.ResponseWriter, r *http.Request) {
	var body struct {
		AnimeID int `json:"animeId"`
		Episode int `json:"episode"`
	}
	if !decode(w, r, &body) {
		return
	}
	id, _ := strconv.Atoi(r.PathValue("id"))
	if body.AnimeID == 0 || body.Episode < 1 {
		send(w, http.StatusBadRequest, map[string]any{"error": "Pick a show and an episode first."})
		return
	}
	found, err := library.MatchFolder(r.Context(), s.store, id, body.AnimeID, body.Episode)
	if err != nil {
		s.fail(w, "local folder", err)
		return
	}
	if found.Files == 0 {
		send(w, http.StatusNotFound, map[string]any{"error": "This file isn't in the folder any more."})
		return
	}
	if err := s.store.EnsureAnime(r.Context(), body.AnimeID); err != nil {
		s.fail(w, "ensure anime", err)
		return
	}
	if err := s.store.AssignLocalFiles(r.Context(), body.AnimeID, found.Episodes); err != nil {
		s.fail(w, "assign local folder", err)
		return
	}
	send(w, http.StatusOK, found)
}

func (s *Server) localStream(w http.ResponseWriter, r *http.Request) {
	id, _ := strconv.Atoi(r.PathValue("id"))
	if id <= 0 {
		http.Error(w, "bad id", http.StatusBadRequest)
		return
	}

	f, err := s.store.LocalFile(r.Context(), id)
	if err != nil {
		s.log.Error("local file", "err", err)
		http.Error(w, "lookup failed", http.StatusBadGateway)
		return
	}
	if f.ID == 0 {
		http.Error(w, "not found", http.StatusNotFound)
		return
	}

	file, err := os.Open(f.Path)
	if err != nil {
		http.Error(w, "file unavailable", http.StatusNotFound)
		return
	}
	defer file.Close()

	info, err := file.Stat()
	if err != nil {
		http.Error(w, "file unavailable", http.StatusNotFound)
		return
	}

	w.Header().Set("Accept-Ranges", "bytes")
	http.ServeContent(w, r, filepath.Base(f.Path), info.ModTime(), file)
}

func sameFolder(a, b string) bool {
	if runtime.GOOS == "windows" || runtime.GOOS == "darwin" {
		return strings.EqualFold(filepath.Clean(a), filepath.Clean(b))
	}
	return filepath.Clean(a) == filepath.Clean(b)
}
