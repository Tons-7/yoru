package install

import (
	"archive/zip"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"path"
	"path/filepath"
	"slices"
	"strings"

	"yoru/internal/config"
	"yoru/internal/proc"
)

type pairFile struct {
	Name string `json:"name"`
	Had  bool   `json:"had"`
	New  string `json:"new"`
}

type pairMark struct {
	Program string     `json:"program"`
	Files   []pairFile `json:"files"`
}

func pairPath(exe string) string { return exe + ".pair" }

func stampOf(path string) string {
	info, err := os.Stat(path)
	switch {
	case err != nil:
		return ""
	case !info.IsDir():
		return fmt.Sprintf("%d %d", info.Size(), info.ModTime().UnixNano())
	case ownFolder(path):
		return fmt.Sprintf("folder %d", info.ModTime().UnixNano())
	}
	return ""
}

func ownFolder(path string) bool {
	name := filepath.Base(path)
	for _, end := range []string{".old", ".new", ".failed"} {
		name = strings.TrimSuffix(name, end)
	}
	return System == "linux" && slices.Contains(folderParts, name)
}

func clear(path string) {
	if ownFolder(path) {
		os.RemoveAll(path)
		return
	}
	os.Remove(path)
}

func readPair(exe string) (pairMark, bool) {
	raw, err := os.ReadFile(pairPath(exe))
	var mark pairMark
	if err != nil || json.Unmarshal(raw, &mark) != nil {
		return pairMark{}, false
	}
	for _, f := range mark.Files {
		if !belongs(f.Name) {
			return pairMark{}, false
		}
	}
	return mark, true
}

func writePair(exe string, mark pairMark) error {
	raw, err := json.Marshal(mark)
	if err != nil {
		return err
	}
	half := pairPath(exe) + ".new"
	f, err := os.Create(half)
	if err != nil {
		return err
	}
	_, err = f.Write(raw)
	if err = errors.Join(err, f.Sync(), f.Close()); err != nil {
		os.Remove(half)
		return err
	}
	return proc.Rename(half, pairPath(exe))
}

func belongs(name string) bool {
	if name == "" || name != filepath.Base(name) || strings.ContainsAny(name, `/\:`) {
		return false
	}
	if System == "linux" {
		return slices.Contains(folderParts, name) || slices.Contains(fileParts, name)
	}
	return name == config.ExeName(config.DesktopName) || strings.EqualFold(filepath.Ext(name), ".dll")
}

func inArchive(f *zip.File) (dir, name string) {
	dir, name = path.Split(strings.ReplaceAll(f.Name, `\`, "/"))
	return dir, name
}

func findExe(files []*zip.File) *zip.File {
	for _, f := range files {
		if _, name := inArchive(f); name == config.ExeName(config.Name) && !f.FileInfo().IsDir() {
			return f
		}
	}
	return nil
}

func unpack(archive, exe string) ([]string, error) {
	r, err := zip.OpenReader(archive)
	if err != nil {
		return nil, err
	}
	defer r.Close()
	program := findExe(r.File)
	if program == nil {
		return nil, fmt.Errorf("%s not in the archive", config.ExeName(config.Name))
	}
	folder, _ := inArchive(program)
	var names []string
	seen := map[string]bool{}
	drop := func() {
		os.Remove(exe + ".new")
		dropNew(exe, names)
	}
	for _, f := range r.File {
		dir, name := inArchive(f)
		if dir != folder || !belongs(name) || f.FileInfo().IsDir() || seen[strings.ToLower(name)] {
			continue
		}
		seen[strings.ToLower(name)] = true
		names = append(names, name)
		if err := writeOut(f, filepath.Join(filepath.Dir(exe), name+".new")); err != nil {
			drop()
			return nil, err
		}
	}
	if err := writeOut(program, exe+".new"); err != nil {
		drop()
		return nil, err
	}
	if !seen[config.ExeName(config.DesktopName)] {
		dropNew(exe, names)
		names = nil
	}
	return names, nil
}

func dropNew(exe string, names []string) {
	for _, name := range names {
		clear(filepath.Join(filepath.Dir(exe), name+".new"))
	}
}

func writeOut(f *zip.File, dest string) error {
	src, err := f.Open()
	if err != nil {
		return err
	}
	defer src.Close()
	return writeFile(src, dest, 0o755)
}

func writeFile(src io.Reader, dest string, mode os.FileMode) error {
	out, err := os.OpenFile(dest, os.O_CREATE|os.O_TRUNC|os.O_WRONLY, mode)
	if err != nil {
		return err
	}
	_, err = io.Copy(out, src)
	if err == nil {
		err = out.Sync()
	}
	return errors.Join(err, out.Close())
}

func swapAll(exe string, names []string) error {
	os.Remove(pairPath(exe))
	if len(names) == 0 {
		return swap(exe, exe+".new")
	}
	dir := filepath.Dir(exe)
	mark := pairMark{Program: stampOf(exe + ".new")}
	for _, name := range names {
		file := filepath.Join(dir, name)
		mark.Files = append(mark.Files, pairFile{Name: name, Had: stampOf(file) != "", New: stampOf(file + ".new")})
	}
	if err := writePair(exe, mark); err != nil {
		return err
	}
	for _, f := range mark.Files {
		if err := moveIn(filepath.Join(dir, f.Name), f.Had); err != nil {
			return errors.Join(fmt.Errorf("%s: %w", f.Name, err), restorePair(exe, mark))
		}
	}
	if err := swap(exe, exe+".new"); err != nil {
		return errors.Join(err, restorePair(exe, mark))
	}
	return nil
}

func moveIn(file string, had bool) error {
	if had {
		return swap(file, file+".new")
	}
	return proc.Rename(file+".new", file)
}

func swap(file, fresh string) error {
	old := file + ".old"
	clear(old)
	if err := proc.Rename(file, old); err != nil {
		return err
	}
	if err := proc.Rename(fresh, file); err != nil {
		proc.Rename(old, file)
		return err
	}
	return nil
}

func restorePair(exe string, mark pairMark) error {
	var errs []error
	for _, f := range mark.Files {
		file := filepath.Join(filepath.Dir(exe), f.Name)
		clear(file + ".new")
		if err := restoreFile(file, f); err != nil {
			errs = append(errs, fmt.Errorf("%s: %w", f.Name, err))
		}
	}
	if len(errs) == 0 {
		os.Remove(pairPath(exe))
	}
	return errors.Join(errs...)
}

func restoreFile(file string, f pairFile) error {
	now := stampOf(file)
	if now != "" && now != f.New || f.Had && stampOf(file+".old") == "" {
		return nil
	}
	failed := file + ".failed"
	if now != "" {
		clear(failed)
		if err := proc.Rename(file, failed); err != nil {
			return err
		}
	}
	if f.Had {
		if err := proc.Rename(file+".old", file); err != nil {
			proc.Rename(failed, file)
			return err
		}
	}
	clear(failed)
	return nil
}

func Settle(exe string) error {
	mark, ok := readPair(exe)
	if !ok || stampOf(exe) == mark.Program {
		return nil
	}
	return restorePair(exe, mark)
}

func cleanPair(exe string) {
	mark, ok := readPair(exe)
	if !ok {
		os.Remove(pairPath(exe))
		mark = pairMark{Program: stampOf(exe), Files: []pairFile{{Name: config.ExeName(config.DesktopName)}}}
	}
	if stampOf(exe) != mark.Program {
		return
	}
	left := false
	for i, f := range mark.Files {
		mark.Files[i].New = ""
		for _, end := range []string{".old", ".new", ".failed"} {
			file := filepath.Join(filepath.Dir(exe), f.Name) + end
			clear(file)
			left = left || stampOf(file) != ""
		}
	}
	if left {
		writePair(exe, mark)
		return
	}
	os.Remove(pairPath(exe))
}
