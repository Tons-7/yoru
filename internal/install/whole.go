package install

import (
	"archive/tar"
	"archive/zip"
	"compress/gzip"
	"context"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"os/exec"
	"path"
	"path/filepath"
	"slices"
	"strings"
	"time"

	"yoru/internal/config"
	"yoru/internal/proc"
)

const (
	appName      = "Yoru.app"
	answerWithin = 30 * time.Second
)

var errForeign = errors.New("the folder holds other files with the names of Yoru's parts")

func stagingOf(root string) string { return filepath.Join(root, ".yoru-update") }

func asideOf(bundle string) string {
	return filepath.Join(filepath.Dir(bundle), "."+filepath.Base(bundle)+".old")
}

func isFolder(path string) bool {
	info, err := os.Stat(path)
	return err == nil && info.IsDir()
}

func askVersion(program string) (string, error) {
	ctx, cancel := context.WithTimeout(context.Background(), answerWithin)
	defer cancel()
	out, err := proc.Hide(exec.CommandContext(ctx, program, "--version")).Output()
	if ctx.Err() != nil {
		return "", errNoAnswer
	}
	if ended, ok := errors.AsType[*exec.ExitError](err); ok {
		if said, _, _ := strings.Cut(strings.TrimSpace(string(ended.Stderr)), "\n"); said != "" {
			err = fmt.Errorf("%s: %w", strings.TrimSpace(said), err)
		}
	}
	return strings.TrimSpace(string(out)), err
}

var (
	appVersion = askVersion
	AppRuns    = runsHere
)

var Starts = func(server, version string) error {
	said, err := askVersion(server)
	if err != nil {
		return fmt.Errorf("the new version doesn't start here: %w", err)
	}
	if said != version {
		return fmt.Errorf("the new version says it is %q, not %s", said, version)
	}
	return nil
}

func runsHere(app, version string) error {
	said, err := appVersion(app)
	if err != nil {
		return fmt.Errorf("the new app doesn't run here: %w", err)
	}
	if said != version {
		return fmt.Errorf("the new app is %q, not %s", said, version)
	}
	return nil
}

func within(name, top string) (string, error) {
	name = strings.TrimPrefix(name, "./")
	if strings.ContainsAny(name, `\:`) || path.IsAbs(name) || !fs.ValidPath(strings.TrimSuffix(name, "/")) {
		return "", fmt.Errorf("the package has a file with a bad name, %q", name)
	}
	rest, ok := strings.CutPrefix(name, top+"/")
	if !ok {
		return "", nil
	}
	return strings.TrimSuffix(rest, "/"), nil
}

func place(dest, top, name string, mode fs.FileMode, src io.Reader) error {
	rest, err := within(name, top)
	if err != nil || rest == "" {
		return err
	}
	to := filepath.Join(dest, filepath.FromSlash(rest))
	switch {
	case mode.IsDir():
		return os.MkdirAll(to, 0o755)
	case !mode.IsRegular():
		return fmt.Errorf("the package has a link, %q", name)
	}
	if err := os.MkdirAll(filepath.Dir(to), 0o755); err != nil {
		return err
	}
	return writeFile(src, to, mode.Perm()|0o600)
}

func unpackZip(archive, top, dest string) error {
	r, err := zip.OpenReader(archive)
	if err != nil {
		return err
	}
	defer r.Close()
	for _, f := range r.File {
		src, err := f.Open()
		if err != nil {
			return err
		}
		err = place(dest, top, f.Name, f.Mode(), src)
		src.Close()
		if err != nil {
			return err
		}
	}
	return nil
}

func unpackTar(archive, top, dest string) error {
	f, err := os.Open(archive)
	if err != nil {
		return err
	}
	defer f.Close()
	plain, err := gzip.NewReader(f)
	if err != nil {
		return err
	}
	defer plain.Close()
	for r := tar.NewReader(plain); ; {
		head, err := r.Next()
		if errors.Is(err, io.EOF) {
			return nil
		}
		if err != nil {
			return err
		}
		if err := place(dest, top, head.Name, head.FileInfo().Mode(), r); err != nil {
			return err
		}
	}
}

func freshStaging(root string) (string, error) {
	staging := stagingOf(root)
	if err := os.RemoveAll(staging); err != nil {
		return "", err
	}
	return staging, os.MkdirAll(staging, 0o755)
}

func installBundle(archive, bundle, version string, ready func() error) error {
	staging, err := freshStaging(filepath.Dir(bundle))
	if err != nil {
		return err
	}
	defer os.RemoveAll(staging)
	fresh := filepath.Join(staging, appName)
	if err := unpackZip(archive, appName, fresh); err != nil {
		return Unpacking{err}
	}
	inside := filepath.Join(fresh, "Contents", "MacOS")
	if err := Starts(filepath.Join(inside, config.Name), version); err != nil {
		return judged(err)
	}
	if err := AppRuns(filepath.Join(inside, config.DesktopName), version); err != nil {
		return judged(err)
	}
	if err := ready(); err != nil {
		return err
	}
	if err := trade(bundle, fresh); err != nil {
		return err
	}
	tellTheMac(bundle)
	return nil
}

func trade(bundle, fresh string) error {
	aside := asideOf(bundle)
	if err := os.RemoveAll(aside); err != nil {
		return err
	}
	if _, err := os.Stat(bundle); errors.Is(err, fs.ErrNotExist) {
		return proc.Rename(fresh, bundle)
	}
	if exchange(bundle, fresh) == nil {
		if err := proc.Rename(fresh, aside); err != nil {
			return errors.Join(err, exchange(bundle, fresh))
		}
		return nil
	}
	if err := proc.Rename(bundle, aside); err != nil {
		return err
	}
	if err := proc.Rename(fresh, bundle); err != nil {
		return errors.Join(err, proc.Rename(aside, bundle))
	}
	return nil
}

func restoreBundle(bundle string) error {
	aside := asideOf(bundle)
	if exchange(bundle, aside) != nil {
		failed := filepath.Join(filepath.Dir(bundle), "."+filepath.Base(bundle)+".failed")
		os.RemoveAll(failed)
		if err := proc.Rename(bundle, failed); err != nil && !errors.Is(err, fs.ErrNotExist) {
			return err
		}
		if err := proc.Rename(aside, bundle); err != nil {
			return errors.Join(err, proc.Rename(failed, bundle))
		}
		os.RemoveAll(failed)
	}
	os.RemoveAll(aside)
	tellTheMac(bundle)
	return nil
}

var tellTheMac = func(bundle string) {
	const register = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister"
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	exec.CommandContext(ctx, register, "-f", bundle).Run()
}

func installFolder(archive, exe, version string, ready func() error) error {
	dir := filepath.Dir(exe)
	staging, err := freshStaging(dir)
	if err != nil {
		return err
	}
	defer os.RemoveAll(staging)
	if err := unpackTar(archive, config.Name, staging); err != nil {
		return Unpacking{err}
	}
	server := filepath.Join(staging, config.Name)
	if err := Starts(server, version); err != nil {
		return judged(err)
	}
	var names []string
	os.Remove(leftOutMark(exe))
	if fits := fitsIn(exe, staging, version); fits != nil {
		if hasApp(exe) {
			return judged(fits)
		}
		os.WriteFile(leftOutMark(exe), []byte(fits.Error()), 0o644)
	} else {
		for _, name := range slices.Concat(folderParts, fileParts) {
			if stampOf(filepath.Join(staging, name)) != "" {
				names = append(names, name)
			}
		}
	}
	for _, name := range names {
		fresh := filepath.Join(dir, name+".new")
		clear(fresh)
		if err := proc.Rename(filepath.Join(staging, name), fresh); err != nil {
			dropNew(exe, names)
			return err
		}
	}
	if err := proc.Rename(server, exe+".new"); err != nil {
		dropNew(exe, names)
		return err
	}
	return takeIn(exe, names, ready)
}

func fitsIn(exe, staging, version string) error {
	if !hasApp(exe) {
		for _, name := range slices.Concat(folderParts, fileParts) {
			if name == "README.txt" {
				continue
			}
			if _, err := os.Lstat(filepath.Join(filepath.Dir(exe), name)); err == nil {
				return fmt.Errorf("%w: %s", errForeign, name)
			}
		}
	}
	return AppRuns(filepath.Join(staging, config.DesktopName), version)
}
