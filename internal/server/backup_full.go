package server

import (
	"context"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"net/http"
	"os"
	"path/filepath"
	"time"

	"yoru/internal/config"
	"yoru/internal/db"
	"yoru/internal/disk"
)

const backupLimit = 8 << 30

func (s *Server) dropHalfBackups() {
	if s.cfg.DataDir() == "" {
		return
	}
	for _, pattern := range []string{".backup-*.db", ".backup-*.db-journal", ".restore-*.db"} {
		left, _ := fs.Glob(os.DirFS(s.cfg.DataDir()), pattern)
		for _, name := range left {
			if err := os.Remove(filepath.Join(s.cfg.DataDir(), name)); err != nil {
				s.log.Warn("remove a half-made backup", "err", err)
			}
		}
	}
}

var backupSpace = disk.Space

func (s *Server) backupShort(ctx context.Context) string {
	need, err := s.store.SnapshotSize(ctx)
	if err != nil {
		return ""
	}
	free, total, drive, err := backupSpace(s.cfg.DataDir())
	if err != nil || total <= 0 || free >= need {
		return ""
	}
	return fmt.Sprintf("Yoru writes the backup to %s first. That needs %d MB free there, and %d MB is.", drive, need>>20+1, free>>20)
}

func (s *Server) fullBackup(w http.ResponseWriter, r *http.Request) {
	if short := s.backupShort(r.Context()); short != "" {
		send(w, http.StatusInsufficientStorage, map[string]any{"error": short})
		return
	}
	if r.URL.Query().Has("check") {
		send(w, http.StatusOK, map[string]any{"ok": true})
		return
	}
	tmp, err := os.CreateTemp(s.cfg.DataDir(), ".backup-*.db")
	if err != nil {
		s.fail(w, "full backup", err)
		return
	}
	path := tmp.Name()
	tmp.Close()
	os.Remove(path)
	defer os.Remove(path)
	if err := s.store.SnapshotTo(r.Context(), path); err != nil {
		s.fail(w, "full backup", err)
		return
	}
	if err := db.PackSubtitles(path, s.ownSubtitles()); err != nil {
		s.fail(w, "full backup", err)
		return
	}
	f, err := os.Open(path)
	if err != nil {
		s.fail(w, "full backup", err)
		return
	}
	defer f.Close()
	name := config.Name + "-backup-" + time.Now().Format("2006-01-02") + ".db"
	w.Header().Set("Content-Type", "application/vnd.sqlite3")
	w.Header().Set("Content-Disposition", `attachment; filename="`+name+`"`)
	w.Header().Set("Cache-Control", "no-store")
	http.ServeContent(w, r, name, time.Now(), f)
}

func restoreRefusal(err error) (int, string) {
	if _, ok := errors.AsType[*http.MaxBytesError](err); ok {
		return http.StatusRequestEntityTooLarge, "That file is too large to be a Yoru backup."
	}
	if _, ok := errors.AsType[*fs.PathError](err); ok {
		return http.StatusInsufficientStorage, "Yoru couldn't write the backup to its drive. Check that the drive has free space."
	}
	return http.StatusBadRequest, "the file didn't arrive whole"
}

func (s *Server) fullRestore(w http.ResponseWriter, r *http.Request) {
	target := db.RestorePath(s.cfg.DatabasePath())
	tmp, err := os.CreateTemp(filepath.Dir(target), ".restore-*.db")
	if err != nil {
		s.fail(w, "restore", err)
		return
	}
	path := tmp.Name()
	_, err = io.Copy(tmp, http.MaxBytesReader(w, r.Body, backupLimit))
	if closed := tmp.Close(); err == nil {
		err = closed
	}
	defer os.Remove(path)
	if err != nil {
		s.log.Error("receive a backup", "err", err)
		code, why := restoreRefusal(err)
		if full := s.fullDrive(err); full != "" {
			code, why = http.StatusInsufficientStorage, full+", so Yoru couldn't write the backup to it. Free some space on it, then try again."
		}
		send(w, code, map[string]any{"error": why})
		return
	}
	if err := db.CheckBackup(path); err != nil {
		msg := err.Error()
		if errors.Is(err, db.ErrNotBackup) {
			msg = "That file isn't a Yoru backup."
		}
		send(w, http.StatusBadRequest, map[string]any{"error": msg})
		return
	}
	os.Remove(target)
	if err := os.Rename(path, target); err != nil {
		s.fail(w, "restore", err)
		return
	}
	if s.relaunch != nil {
		go func() {
			time.Sleep(time.Second)
			s.relaunch()
		}()
	}
	send(w, http.StatusOK, map[string]any{"restart": s.relaunch != nil})
}
