package main

import (
	"archive/tar"
	"archive/zip"
	"bytes"
	"compress/gzip"
	"errors"
	"flag"
	"fmt"
	"io"
	"maps"
	"os"
	"os/exec"
	"path"
	"path/filepath"
	"slices"
	"strings"
	"time"
)

func main() {
	pack := flag.String("package", "", "the whole new Yoru, as released for that system")
	version := flag.String("version", "", "the version it holds")
	target := flag.String("target", "", "system/chip, such as darwin/arm64")
	out := flag.String("out", "", "the zip older copies of Yoru download")
	root := flag.String("root", ".", "the repository")
	flag.Parse()
	if err := build(*root, *pack, *version, *target, *out); err != nil {
		fmt.Fprintln(os.Stderr, "mover:", err)
		os.Exit(1)
	}
}

func build(root, pack, version, target, out string) (err error) {
	goos, goarch, ok := strings.Cut(target, "/")
	if pack == "" || version == "" || out == "" || !ok {
		return errors.New("-package, -version, -target and -out are all needed")
	}
	if out, err = filepath.Abs(out); err != nil {
		return err
	}
	if err := holds(pack, version); err != nil {
		return err
	}
	payload := filepath.Join(root, "cmd", "mover", "payload")
	held := filepath.Join(payload, filepath.Base(pack))
	if err := empty(payload); err != nil {
		return err
	}
	defer func() { err = errors.Join(err, empty(payload)) }()
	if err := copyFile(pack, held); err != nil {
		return err
	}

	work, err := os.MkdirTemp("", "yoru-mover-")
	if err != nil {
		return err
	}
	defer os.RemoveAll(work)
	name := "yoru"
	flags := "-s -w -X main.version=" + version
	if goos == "windows" {
		name += ".exe"
		flags += " -H windowsgui"
	}
	program := filepath.Join(work, name)
	cmd := exec.Command("go", "build", "-trimpath", "-ldflags", flags, "-o", program, "./cmd/mover")
	cmd.Dir = root
	cmd.Env = append(os.Environ(), "CGO_ENABLED=0", "GOOS="+goos, "GOARCH="+goarch)
	cmd.Stdout, cmd.Stderr = os.Stdout, os.Stderr
	if err := cmd.Run(); err != nil {
		return fmt.Errorf("go build: %w", err)
	}
	return zipOne(program, name, out)
}

func holds(pack, version string) error {
	missing := map[string]bool{"yoru": true, "yoru-desktop": true}
	look := func(name string, body io.Reader) error {
		name = strings.TrimSuffix(path.Base(name), ".exe")
		if !missing[name] {
			return nil
		}
		raw, err := io.ReadAll(body)
		if err != nil {
			return err
		}
		if !bytes.Contains(raw, []byte(version)) {
			return fmt.Errorf("%s in %s is not version %s", name, filepath.Base(pack), version)
		}
		delete(missing, name)
		return nil
	}
	if err := eachFile(pack, look); err != nil {
		return err
	}
	if len(missing) > 0 {
		return fmt.Errorf("%s lacks %v", filepath.Base(pack), slices.Sorted(maps.Keys(missing)))
	}
	return nil
}

func eachFile(pack string, look func(string, io.Reader) error) error {
	if strings.HasSuffix(pack, ".zip") {
		z, err := zip.OpenReader(pack)
		if err != nil {
			return err
		}
		defer z.Close()
		for _, f := range z.File {
			if f.FileInfo().IsDir() {
				continue
			}
			body, err := f.Open()
			if err != nil {
				return err
			}
			err = look(f.Name, body)
			body.Close()
			if err != nil {
				return err
			}
		}
		return nil
	}
	f, err := os.Open(pack)
	if err != nil {
		return err
	}
	defer f.Close()
	g, err := gzip.NewReader(f)
	if err != nil {
		return err
	}
	for t := tar.NewReader(g); ; {
		head, err := t.Next()
		if errors.Is(err, io.EOF) {
			return nil
		}
		if err != nil {
			return err
		}
		if head.Typeflag == tar.TypeReg {
			if err := look(head.Name, t); err != nil {
				return err
			}
		}
	}
}

func empty(payload string) error {
	list, err := os.ReadDir(payload)
	if err != nil {
		return err
	}
	for _, e := range list {
		if e.Name() != ".gitignore" {
			if err := os.Remove(filepath.Join(payload, e.Name())); err != nil {
				return err
			}
		}
	}
	return nil
}

func copyFile(from, to string) error {
	src, err := os.Open(from)
	if err != nil {
		return err
	}
	defer src.Close()
	dest, err := os.Create(to)
	if err != nil {
		return err
	}
	_, err = io.Copy(dest, src)
	return errors.Join(err, dest.Close())
}

func zipOne(program, name, out string) error {
	src, err := os.Open(program)
	if err != nil {
		return err
	}
	defer src.Close()
	dest, err := os.Create(out)
	if err != nil {
		return err
	}
	w := zip.NewWriter(dest)
	head := &zip.FileHeader{Name: name, Method: zip.Deflate, Modified: time.Now()}
	head.SetMode(0o755)
	entry, err := w.CreateHeader(head)
	if err == nil {
		_, err = io.Copy(entry, src)
	}
	return errors.Join(err, w.Close(), dest.Close())
}
