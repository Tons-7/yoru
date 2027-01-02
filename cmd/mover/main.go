package main

//go:generate go run github.com/tc-hib/go-winres@v0.3.3 simply --arch amd64,arm64 --product-name Yoru --file-description Yoru --manifest gui --icon ../../web/public/icon-512.png --out rsrc

import (
	"embed"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"sync"
	"time"

	"yoru/internal/config"
	"yoru/internal/install"
	"yoru/internal/proc"
	"yoru/internal/shortcut"
)

var version = "dev"

var letGo = func() {}

const firstStart = 3 * time.Minute

const noHandover = "--from-app"

func watched(args []string) []string { return append([]string{noHandover}, install.Carried(args)...) }

//go:embed all:payload
var payload embed.FS

func main() {
	exe, err := os.Executable()
	if err == nil {
		err = alone(exe, os.Args[1:])
	}
	if err != nil {
		note(err)
		tell(proc.Alert, "Yoru could not update", "Yoru "+version+" can't be put in place here. Download it from Yoru's page on GitHub and replace this one. "+
			"Your history and settings stay.\n\n"+err.Error())
		os.Exit(1)
	}
}

func tell(show func(title, text string), title, text string) {
	if config.Env("NO_WINDOW") == "" {
		show(title, text)
	}
}

func alone(exe string, args []string) error {
	home, _ := os.UserHomeDir()
	target := install.Target(exe, home)
	if target != exe && install.Version(target) >= version && !install.FirstStartWaits() {
		os.Remove(exe + ".old")
		if err := shortcut.Moved(exe, target); err != nil {
			note(err)
		}
		return install.Start(target, install.Carried(args))
	}
	dir := config.DefaultDataDir()
	if err := os.MkdirAll(dir, 0o700); err != nil {
		return err
	}
	lock := filepath.Join(dir, "moving.lock")
	unlock, err := proc.Lock(lock)
	if errors.Is(err, proc.ErrHeld) {
		tell(proc.Tell, "Yoru is updating", "It opens by itself in a moment.")
		return nil
	}
	if err == nil {
		letGo = sync.OnceFunc(func() {
			unlock()
			os.Remove(lock)
		})
		defer letGo()
	}
	install.WaitFor(args, time.Minute)
	if target != exe {
		return moveInto(exe, target, home, args)
	}
	return move(exe, args)
}

func move(exe string, args []string) error {
	back := false
	putBack := func() (err error) {
		if !back {
			back, err = install.PutBack(exe)
		}
		return err
	}
	if err := unpack(exe, putBack); err != nil {
		if perr := putBack(); perr != nil || !back {
			return errors.Join(err, perr)
		}
		return stepBack(exe, args, err)
	}
	if !back {
		if err := install.SetMoverAside(exe); err != nil {
			note(err)
		}
	}
	err := install.Start(exe, install.ArgsAfter(os.Getpid(), args))
	if err == nil || !back {
		return err
	}
	if rerr := install.Rollback(exe); rerr != nil {
		return errors.Join(err, rerr)
	}
	return stepBack(exe, args, install.Refused{Err: err})
}

func stepBack(exe string, args []string, why error) error {
	note(why)
	_, refused := errors.AsType[install.Refused](why)
	if refused {
		install.RememberFailed(exe, version)
	}
	if err := install.Start(exe, install.Carried(args)); err != nil {
		return err
	}
	letGo()
	if refused {
		return nil
	}
	next := "You can update again later."
	if install.System == "darwin" && errors.Is(why, os.ErrPermission) {
		next = "Yoru may not change the folder it is in. Install the new version with the line for Mac on Yoru's page on GitHub. Your history and settings stay."
	}
	tell(proc.Alert, "The update didn't finish", "Yoru "+version+" couldn't be put in place this time, so the version you had is back. "+
		next+"\n\n"+why.Error())
	return nil
}

func moveInto(exe, target, home string, args []string) error {
	undo := func() {}
	starting := install.Version(target) >= version && install.FirstStartWaits()
	if starting {
		undo = func() {
			if err := takeBack(target, "", false, false); err != nil {
				note(err)
			}
		}
	}
	if install.Version(target) < version {
		if err := unpack(target, nil); err != nil {
			return returnTo(exe, args, err)
		}
		settings := filepath.Join(home, "Library", "Application Support", "Yoru")
		_, missing := os.Stat(filepath.Join(settings, "config.toml"))
		carried := config.Carry(filepath.Dir(exe), settings)
		if carried != nil {
			note(carried)
		}
		undo = func() {
			if err := takeBack(target, settings, missing == nil, carried == nil); err != nil {
				note(err)
			}
		}
	}
	if err := install.AwaitFirstStart(version); err != nil {
		note(err)
	}
	if err := install.NoteMoved(filepath.Dir(exe)); err != nil {
		note(err)
	}
	os.Setenv(install.Quiet, "1")
	app, err := install.Launch(target, watched(args))
	os.Unsetenv(install.Quiet)
	if err == nil {
		served, gone := install.Served(app, firstStart)
		if !served && !gone {
			return nil
		}
		if gone && starting && install.GaveWay(app) {
			letGo()
			tell(proc.Tell, "Yoru is still starting", "The first start after an update can take a few minutes. It opens by itself.")
			return nil
		}
		if gone {
			err = errors.New("the new version stopped before it was ready")
		}
	}
	if err != nil {
		install.FirstStartDone()
		install.ForgetMoved()
		undo()
		return returnTo(exe, args, install.Refused{Err: err})
	}
	os.Remove(exe + ".old")
	if err := shortcut.Moved(exe, target); err != nil {
		note(err)
	}
	return nil
}

func takeBack(target, settings string, hadSettings, carried bool) error {
	var err error
	if install.HasPrevious(target) {
		err = install.Rollback(target)
	} else {
		install.Discard(target)
	}
	if !carried {
		return err
	}
	file := filepath.Join(settings, "config.toml")
	if hadSettings {
		return errors.Join(err, os.Rename(file+".before", file))
	}
	return errors.Join(err, os.Remove(file))
}

func returnTo(exe string, args []string, why error) error {
	back, err := install.PutBack(exe)
	if err != nil || !back {
		return errors.Join(why, err)
	}
	install.DropMover(exe)
	return stepBack(exe, args, why)
}

func unpack(target string, ready func() error) error {
	if err := os.MkdirAll(install.Root(target), 0o755); err != nil {
		return err
	}
	archive, err := takeOut(install.Root(target))
	if err != nil {
		return err
	}
	defer os.Remove(archive)
	return install.InstallWhen(archive, target, version, ready)
}

func takeOut(dir string) (string, error) {
	name := install.PackageName(version)
	src, err := payload.Open("payload/" + name)
	if err != nil {
		return "", fmt.Errorf("the new version is missing in this file: %w", err)
	}
	defer src.Close()
	path := filepath.Join(dir, install.PackagePrefix+name)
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
