package server

import (
	"errors"
	"io/fs"
	"path/filepath"

	"yoru/internal/config"
	"yoru/internal/db"
	"yoru/internal/proc"
	"yoru/internal/torrent"
)

func (s *Server) fullDrive(err error) string {
	if !db.Full(err) && !proc.DiskFull(err) {
		return ""
	}
	if config.OnPhone {
		return "This device's storage is full"
	}
	dir, what := s.cfg.DataDir(), "Yoru's data"
	if at, ok := errors.AsType[*fs.PathError](err); ok && s.cfg.CacheDir != "" && torrent.Within(s.cfg.CacheDir, at.Path) {
		dir, what = s.cfg.CacheDir, "the episodes"
	}
	if drive := filepath.VolumeName(dir); drive != "" {
		return "Drive " + drive + " on the PC is full"
	}
	return "The drive with " + what + " is full"
}
