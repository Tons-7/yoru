package main

//go:generate go run github.com/tc-hib/go-winres@v0.3.3 simply --arch amd64,arm64 --product-name Yoru --file-description Yoru --manifest gui --icon ../../web/public/icon-512.png --out rsrc

import (
	"embed"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"time"

	"yoru/internal/config"
	"yoru/internal/install"
	"yoru/internal/proc"
)

var version = "dev"

//go:embed all:payload
var payload embed.FS

func main() {
	install.WaitFor(os.Args[1:], time.Minute)
	exe, err := os.Executable()
	if err == nil {
		err = move(exe, os.Args[1:])
	}
	if err != nil {
		note(err)
		if config.Env("NO_WINDOW") == "" {
			proc.Alert("Yoru could not update", "Yoru "+version+" can't be put in place here. Download it from Yoru's page on GitHub and replace this one. "+
				"Your history and settings stay.\n\n"+err.Error())
		}
		os.Exit(1)
	}
}

func move(exe string, args []string) error {
	home, _ := os.UserHomeDir()
	target := install.Target(exe, home)
	if target != exe && install.Version(target) >= version {
		return start(target, args)
	}
	if install.FailedBefore(exe, version) {
		return errors.New("It was tried before and didn't start.")
	}
	if err := os.MkdirAll(install.Root(target), 0o755); err != nil {
		return err
	}
	archive, err := takeOut(install.Root(target))
	if err != nil {
		return err
	}
	defer os.Remove(archive)
	back, err := install.PutBack(exe)
	if err != nil {
		return err
	}
	if err := install.Install(archive, target, version); err != nil {
		if !back {
			return err
		}
		note(err)
		install.RememberFailed(exe, version)
		return install.Start(exe, install.Carried(args))
	}
	if target != exe {
		if err := config.Carry(filepath.Dir(exe), filepath.Join(home, "Library", "Application Support", "Yoru")); err != nil {
			note(err)
		}
		if err := install.TakeThePlace(exe); err != nil {
			note(err)
		}
	}
	err = start(target, args)
	if err == nil || target != exe || !back {
		return err
	}
	note(err)
	if err := install.Rollback(exe); err != nil {
		return err
	}
	install.RememberFailed(exe, version)
	return install.Start(exe, install.Carried(args))
}

func start(exe string, args []string) error {
	return install.Start(exe, install.ArgsAfter(os.Getpid(), args))
}

func takeOut(dir string) (string, error) {
	name := install.PackageName(version)
	src, err := payload.Open("payload/" + name)
	if err != nil {
		return "", fmt.Errorf("the new version is missing in this file: %w", err)
	}
	defer src.Close()
	path := filepath.Join(dir, ".yoru-package-"+name)
	out, err := os.Create(path)
	if err != nil {
		return "", err
	}
	_, err = io.Copy(out, src)
	if err = errors.Join(err, out.Close()); err != nil {
		os.Remove(path)
		return "", err
	}
	return path, nil
}

func note(err error) {
	fmt.Fprintln(os.Stderr, "yoru:", err)
	dir := config.DefaultDataDir()
	if os.MkdirAll(dir, 0o700) == nil {
		os.WriteFile(filepath.Join(dir, "update-problem.txt"), []byte(time.Now().Format(time.RFC3339)+" "+version+": "+err.Error()+"\n"), 0o600)
	}
}
