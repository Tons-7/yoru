package install

import (
	"archive/tar"
	"archive/zip"
	"compress/gzip"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"maps"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"slices"
	"strings"
	"testing"
	"time"

	"yoru/internal/config"
)

var (
	yoruFile = config.ExeName(config.Name)
	appFile  = config.ExeName(config.DesktopName)
)

type files map[string]string

func put(t *testing.T, dir string, all files) {
	t.Helper()
	before := time.Now().Add(-24 * time.Hour)
	for name, body := range all {
		path := filepath.Join(dir, filepath.FromSlash(name))
		if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, []byte(body), 0o755); err != nil {
			t.Fatal(err)
		}
		os.Chtimes(path, before, before)
	}
}

func all(t *testing.T, dir string) files {
	t.Helper()
	out := files{}
	err := filepath.WalkDir(dir, func(path string, d fs.DirEntry, err error) error {
		if err != nil || d.IsDir() {
			return err
		}
		body, err := os.ReadFile(path)
		name, _ := filepath.Rel(dir, path)
		out[filepath.ToSlash(name)] = string(body)
		return err
	})
	if err != nil {
		t.Fatal(err)
	}
	return out
}

func same(t *testing.T, when, dir string, want files) {
	t.Helper()
	if got := all(t, dir); !maps.Equal(got, want) {
		t.Errorf("%s: %v, want %v", when, got, want)
	}
}

func on(t *testing.T, system string) {
	t.Helper()
	wasSystem, wasVersion, wasTell, wasStarts := System, appVersion, tellTheMac, Starts
	System, chip = system, "amd64"
	Starts = func(server, version string) error {
		body, err := os.ReadFile(server)
		if err == nil && string(body) == "broken" {
			err = errors.New("it doesn't start")
		}
		return err
	}
	tellTheMac = func(string) {}
	appVersion = func(app string) (string, error) {
		body, err := os.ReadFile(app)
		return strings.TrimPrefix(string(body), "app "), err
	}
	t.Cleanup(func() {
		System, chip, appVersion, tellTheMac, Starts = wasSystem, runtime.GOARCH, wasVersion, wasTell, wasStarts
	})
}

func zipped(t *testing.T, all files) string {
	t.Helper()
	path := filepath.Join(t.TempDir(), "new.zip")
	f, err := os.Create(path)
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	w := zip.NewWriter(f)
	for _, name := range slices.Sorted(maps.Keys(all)) {
		e, err := w.Create(name)
		if err != nil {
			t.Fatal(err)
		}
		e.Write([]byte(all[name]))
	}
	if err := w.Close(); err != nil {
		t.Fatal(err)
	}
	return path
}

func tarred(t *testing.T, all files) string {
	t.Helper()
	path := filepath.Join(t.TempDir(), "new.tar.gz")
	f, err := os.Create(path)
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	g := gzip.NewWriter(f)
	w := tar.NewWriter(g)
	for _, name := range slices.Sorted(maps.Keys(all)) {
		kind := byte(tar.TypeReg)
		if all[name] == "link" {
			kind = tar.TypeSymlink
		}
		head := &tar.Header{Name: name, Mode: 0o755, Typeflag: kind, Linkname: "/etc"}
		if kind == tar.TypeReg {
			head.Size = int64(len(all[name]))
		}
		if err := w.WriteHeader(head); err != nil {
			t.Fatal(err)
		}
		if kind == tar.TypeReg {
			w.Write([]byte(all[name]))
		}
	}
	if err := errors.Join(w.Close(), g.Close()); err != nil {
		t.Fatal(err)
	}
	return path
}

func TestAnUpdateCutOffHalfwayIsSettledAtTheNextStart(t *testing.T) {
	on(t, "windows")
	here := files{yoruFile: "y1", appFile: "a1", "b.dll": "d1"}
	fresh := files{appFile: "a2", "b.dll": "d2", "c.dll": "d2 more"}
	for steps := range 6 {
		dir := t.TempDir()
		exe := filepath.Join(dir, yoruFile)
		put(t, dir, here)
		os.WriteFile(exe+".new", []byte("y2"), 0o755)
		mark := pairMark{Program: stampOf(exe + ".new")}
		for _, name := range []string{appFile, "b.dll", "c.dll"} {
			path := filepath.Join(dir, name+".new")
			os.WriteFile(path, []byte(fresh[name]), 0o755)
			mark.Files = append(mark.Files, pairFile{Name: name, Had: here[name] != "", New: stampOf(path)})
		}
		if err := writePair(exe, mark); err != nil {
			t.Fatal(err)
		}
		for i, move := range [][2]string{
			{appFile, appFile + ".old"}, {appFile + ".new", appFile},
			{"b.dll", "b.dll.old"}, {"b.dll.new", "b.dll"}, {"c.dll.new", "c.dll"},
		} {
			if i < steps {
				if err := os.Rename(filepath.Join(dir, move[0]), filepath.Join(dir, move[1])); err != nil {
					t.Fatal(err)
				}
			}
		}
		if err := Settle(exe); err != nil {
			t.Fatal(err)
		}
		Cleanup(exe)
		same(t, fmt.Sprintf("cut off after %d moves", steps), dir, here)
	}
}

func TestAChangedMarkReachesNoOtherFile(t *testing.T) {
	for _, system := range []string{"windows", "linux"} {
		on(t, system)
		dir := t.TempDir()
		exe := filepath.Join(dir, yoruFile)
		here := files{yoruFile: "y", "config.toml": "mine", "config.toml.old": "x", "cache/one": "1"}
		put(t, dir, here)
		for _, name := range []string{"config.toml", "../x.dll", `..\x.dll`, "C:x.dll", "", "cache", "..", "lib/x"} {
			raw, _ := json.Marshal(pairMark{Files: []pairFile{{Name: name, New: stampOf(filepath.Join(dir, "config.toml"))}}})
			os.WriteFile(pairPath(exe), raw, 0o644)
			if _, ok := readPair(exe); ok {
				t.Errorf("%s: a mark that names %q was read", system, name)
			}
			Settle(exe)
		}
		Cleanup(exe)
		same(t, system, dir, here)
	}
}

func TestTheMacAppIsReplacedWhole(t *testing.T) {
	const in = "Yoru.app/Contents/MacOS/"
	here := files{in + "yoru": "y1", "Yoru.app/Contents/Resources/old": "o", "Other.app/x": "x"}
	fresh := files{in + "yoru": "y2", in + "yoru-desktop": "app 2", "Yoru.app/Contents/Frameworks/libav.dylib": "l", "Read me first.txt": "r"}
	after := maps.Clone(fresh)
	delete(after, "Read me first.txt")
	after["Other.app/x"] = "x"
	on(t, "darwin")

	dir := t.TempDir()
	exe := filepath.Join(dir, filepath.FromSlash(in+"yoru"))
	put(t, dir, here)
	if err := Install(zipped(t, fresh), exe, "2"); err != nil {
		t.Fatal(err)
	}
	if !HasPrevious(exe) {
		t.Error("the old app is not kept aside")
	}
	if err := Rollback(exe); err != nil {
		t.Fatal(err)
	}
	same(t, "put back", dir, here)

	if err := Install(zipped(t, fresh), exe, "2"); err != nil {
		t.Fatal(err)
	}
	Cleanup(exe)
	same(t, "the new version serves", dir, after)

	for name, bad := range map[string]files{
		"no server":       {in + "yoru-desktop": "app 2"},
		"another version": {in + "yoru": "y", in + "yoru-desktop": "app 1"},
		"out of the app":  {in + "yoru": "y", in + "yoru-desktop": "app 2", "Yoru.app/../../evil": "e"},
		"nothing":         {},
	} {
		if err := Install(zipped(t, bad), exe, "2"); err == nil {
			t.Errorf("%s: installed", name)
		}
		same(t, name, dir, after)
	}
}

func TestTheLinuxFolderIsReplacedAroundWhatIsTheUsers(t *testing.T) {
	on(t, "linux")
	mine := files{"config.toml": "mine", "cache/one.mkv": "1", "bin/ffmpeg": "f"}
	with := func(more files) files {
		out := maps.Clone(mine)
		maps.Copy(out, more)
		return out
	}
	pack := func(n string) files {
		return files{"yoru/yoru": "y" + n, "yoru/yoru-desktop": "app " + n, "yoru/lib/libav.so." + n: "l" + n, "yoru/licenses/FFMPEG.txt": "t", "yoru/README.txt": "r" + n}
	}
	put2 := func(n string) files {
		out := files{}
		for name, body := range pack(n) {
			out[strings.TrimPrefix(name, "yoru/")] = body
		}
		return with(out)
	}
	old := with(files{"yoru": "y0", "README.txt": "r0"})
	dir := t.TempDir()
	exe := filepath.Join(dir, "yoru")
	put(t, dir, old)
	before := old
	for _, n := range []string{"1", "2"} {
		if err := Install(tarred(t, pack(n)), exe, n); err != nil {
			t.Fatal(err)
		}
		if err := Rollback(exe); err != nil {
			t.Fatal(err)
		}
		Cleanup(exe)
		same(t, "put back from "+n, dir, before)
		if err := Install(tarred(t, pack(n)), exe, n); err != nil {
			t.Fatal(err)
		}
		if err := Settle(exe); err != nil {
			t.Fatal(err)
		}
		Cleanup(exe)
		before = put2(n)
		same(t, "version "+n, dir, before)
	}
	bad := pack("3")
	bad["yoru/lib/link"] = "link"
	if err := Install(tarred(t, bad), exe, "3"); err == nil {
		t.Error("a package with a link was installed")
	}
	same(t, "after a bad package", dir, before)
}

func TestForeignFilesKeepTheAppOutOnLinux(t *testing.T) {
	on(t, "linux")
	dir := t.TempDir()
	put(t, dir, files{"yoru": "y1", "lib/mine.so": "mine"})
	pack := tarred(t, files{"yoru/yoru": "y2", "yoru/yoru-desktop": "app 2", "yoru/lib/libav.so": "l"})
	if err := Install(pack, filepath.Join(dir, "yoru"), "2"); err != nil {
		t.Fatal(err)
	}
	if why := LeftOut(filepath.Join(dir, "yoru")); !strings.Contains(why, "lib") {
		t.Errorf("the reason is %q", why)
	}
	Cleanup(filepath.Join(dir, "yoru"))
	same(t, "after", dir, files{"yoru": "y2", "lib/mine.so": "mine"})
}

func TestAVersionThatDoesNotStartTouchesNothing(t *testing.T) {
	for system, c := range map[string]struct {
		exe  string
		pack func(*testing.T, files) string
		in   string
		app  string
	}{
		"windows": {yoruFile, zipped, "", appFile},
		"darwin":  {"Yoru.app/Contents/MacOS/yoru", zipped, "Yoru.app/Contents/MacOS/", "yoru-desktop"},
		"linux":   {"yoru", tarred, "yoru/", "yoru-desktop"},
	} {
		on(t, system)
		dir := t.TempDir()
		here := files{c.exe: "y1", "config.toml": "mine"}
		put(t, dir, here)
		pack := c.pack(t, files{c.in + filepath.Base(c.exe): "broken", c.in + c.app: "app 2"})
		err := Install(pack, filepath.Join(dir, filepath.FromSlash(c.exe)), "2")
		if _, refused := errors.AsType[Refused](err); !refused {
			t.Errorf("%s: a server that doesn't start gives %v", system, err)
		}
		same(t, system, dir, here)
	}
}

func TestAnAppThatDoesNotRunTouchesNothing(t *testing.T) {
	on(t, "windows")
	was := appVersion
	dir := t.TempDir()
	exe := filepath.Join(dir, yoruFile)
	here := files{yoruFile: "y1"}
	put(t, dir, here)
	pack := zipped(t, files{yoruFile: "y2", appFile: "app 2"})
	for why, c := range map[string]struct {
		err     error
		refused bool
	}{
		"missing parts": {errors.New("exit status 1"), true},
		"no answer":     {errNoAnswer, false},
		"not allowed":   {os.ErrPermission, false},
	} {
		appVersion = func(string) (string, error) { return "", c.err }
		err := Install(pack, exe, "2")
		if _, refused := errors.AsType[Refused](err); err == nil || refused != c.refused {
			t.Errorf("%s: %v, refused %v", why, err, refused)
		}
		same(t, why, dir, here)
	}
	appVersion = was
	held := errors.New("held")
	if err := InstallWhen(pack, exe, "2", func() error { return held }); !errors.Is(err, held) {
		t.Errorf("told %v", err)
	}
	same(t, "the old one could not be put back first", dir, here)
}

func TestTheFirstStartIsWaitedFor(t *testing.T) {
	t.Setenv("LOCALAPPDATA", t.TempDir())
	if err := os.MkdirAll(filepath.Dir(firstStartMark()), 0o755); err != nil {
		t.Fatal(err)
	}
	if os.Getenv("YORU_TEST_GIVES_WAY") != "" {
		os.Exit(InUse)
	}
	app := func(env ...string) *exec.Cmd {
		cmd := exec.Command(os.Args[0], "-test.run=^TestTheFirstStartIsWaitedFor$")
		if env == nil {
			cmd.Args[1] = "-test.run=^$"
		}
		cmd.Env = append(os.Environ(), env...)
		if err := cmd.Start(); err != nil {
			t.Fatal(err)
		}
		return cmd
	}
	if err := AwaitFirstStart("2"); err != nil || !FirstStartWaits() {
		t.Fatal("the mark is missing", err)
	}
	ended := app()
	if served, gone := Served(ended, time.Minute); served || !gone || GaveWay(ended) {
		t.Error("a program that ended early counts as served", served, gone)
	}
	second := app("YORU_TEST_GIVES_WAY=1")
	if _, gone := Served(second, time.Minute); !gone || !GaveWay(second) {
		t.Error("a second Yoru that left for the first looks broken", second.ProcessState)
	}
	FirstStartDone()
	if served, gone := Served(app(), time.Minute); !served || gone {
		t.Error("a program that served does not count", served, gone)
	}
}

func TestTheMoverPutsTheOldYoruBack(t *testing.T) {
	on(t, "windows")
	dir := t.TempDir()
	exe := filepath.Join(dir, yoruFile)
	put(t, dir, files{yoruFile: "mover", yoruFile + ".old": "y1"})
	if back, err := PutBack(exe); err != nil || !back {
		t.Fatal(back, err)
	}
	same(t, "the old one is back", dir, files{yoruFile: "y1", yoruFile + ".failed": "mover"})
	if err := Install(zipped(t, files{yoruFile: "y2", appFile: "app 2"}), exe, "2"); err != nil {
		t.Fatal(err)
	}
	same(t, "moved", dir, files{yoruFile: "y2", appFile: "app 2", yoruFile + ".old": "y1", yoruFile + ".failed": "mover", yoruFile + ".pair": all(t, dir)[yoruFile+".pair"]})
	Cleanup(exe)
	same(t, "the new version serves", dir, files{yoruFile: "y2", appFile: "app 2"})
	if back, err := PutBack(exe); err != nil || back {
		t.Error("something was put back without an old Yoru", err)
	}
}

func TestAPlainMacCopyMovesIntoAnApp(t *testing.T) {
	on(t, "darwin")
	home := t.TempDir()
	inside := filepath.Join(home, "Yoru.app", "Contents", "MacOS", "yoru")
	if got := Target(inside, home); got != inside {
		t.Errorf("an app goes to %s", got)
	}
	plain := filepath.Join(home, "stuff", "yoru")
	if got := filepath.ToSlash(Target(plain, home)); !strings.HasSuffix(got, "Applications/Yoru.app/Contents/MacOS/yoru") {
		t.Errorf("a plain copy goes to %s", got)
	}
}
