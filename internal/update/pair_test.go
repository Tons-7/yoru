package update

import (
	"archive/zip"
	"crypto/ed25519"
	"crypto/rand"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"log/slog"
	"maps"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"yoru/internal/config"
	"yoru/internal/proc"
)

var (
	yoruFile = config.ExeName(config.Name)
	appFile  = config.ExeName(config.DesktopName)
)

type files map[string]string

func putFiles(t *testing.T, dir string, all files) {
	t.Helper()
	for name, body := range all {
		if err := os.WriteFile(filepath.Join(dir, name), []byte(body), 0o755); err != nil {
			t.Fatal(err)
		}
	}
}

func putOldFiles(t *testing.T, dir string, all files) {
	t.Helper()
	putFiles(t, dir, all)
	before := time.Now().Add(-24 * time.Hour)
	for name := range all {
		if err := os.Chtimes(filepath.Join(dir, name), before, before); err != nil {
			t.Fatal(err)
		}
	}
}

func inFolder(t *testing.T, dir string) files {
	t.Helper()
	list, err := os.ReadDir(dir)
	if err != nil {
		t.Fatal(err)
	}
	out := files{}
	for _, e := range list {
		body, _ := os.ReadFile(filepath.Join(dir, e.Name()))
		out[e.Name()] = string(body)
	}
	return out
}

func same(t *testing.T, when, dir string, want files) {
	t.Helper()
	if got := inFolder(t, dir); !maps.Equal(got, want) {
		t.Errorf("%s: %v, want %v", when, got, want)
	}
}

func programs(t *testing.T, when, dir string, want files) {
	t.Helper()
	got := inFolder(t, dir)
	for name := range got {
		if name != yoruFile && name != appFile && !strings.EqualFold(filepath.Ext(name), ".dll") {
			delete(got, name)
		}
	}
	if !maps.Equal(got, want) {
		t.Errorf("%s: %v, want %v", when, got, want)
	}
}

func madeArchive(t *testing.T, path string, all files) {
	t.Helper()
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
}

func readyToInstall(t *testing.T, here, archive files) (u *Updater, dir string) {
	t.Helper()
	setVersion(t, "2026.12.29")
	dir = t.TempDir()
	putOldFiles(t, dir, here)
	u = New(nil, filepath.Join(dir, yoruFile), t.TempDir(), slog.New(slog.DiscardHandler))
	name := AssetName("2026.12.30")
	path := filepath.Join(u.staging, name)
	madeArchive(t, path, archive)
	raw, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	pub, priv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	was := signingKey
	signingKey = pub
	t.Cleanup(func() { signingKey = was })
	sum := sha256.Sum256(raw)
	sums := fmt.Appendf(nil, "%s  %s\n", hex.EncodeToString(sum[:]), name)
	mark, _ := json.Marshal(stagedMark{Version: "2026.12.30", Archive: name})
	putFiles(t, u.staging, files{sumsFile: string(sums), sigFile: string(ed25519.Sign(priv, sums)), "staged.json": string(mark)})
	u.status.Stage, u.status.Staged = StageReady, "2026.12.30"
	u.launch = func(string) error { return nil }
	return u, dir
}

func TestYoruAndTheAppAreReplacedTogether(t *testing.T) {
	for name, c := range map[string]struct{ here, archive, after files }{
		"both": {
			files{yoruFile: "y1", appFile: "a1", "avcodec-63.dll": "d1"},
			files{yoruFile: "y2", appFile: "a2", "avcodec-63.dll": "d2", "README.txt": "r"},
			files{yoruFile: "y2", appFile: "a2", "avcodec-63.dll": "d2"},
		},
		"the app is new": {
			files{yoruFile: "y1"},
			files{"yoru/" + yoruFile: "y2", "yoru/" + appFile: "a2", "yoru/new.dll": "d", "other/bad.dll": "x"},
			files{yoruFile: "y2", appFile: "a2", "new.dll": "d"},
		},
		"no app in the release": {
			files{yoruFile: "y1", appFile: "a1"},
			files{yoruFile: "y2", "alone.dll": "d"},
			files{yoruFile: "y2", appFile: "a1"},
		},
		"no app anywhere": {files{yoruFile: "y1"}, files{yoruFile: "y2"}, files{yoruFile: "y2"}},
	} {
		t.Run(name, func(t *testing.T) {
			u, dir := readyToInstall(t, c.here, c.archive)
			if err := u.Install(); err != nil {
				t.Fatal(err)
			}
			programs(t, "installed", dir, c.after)
			if err := Settle(u.exe); err != nil {
				t.Fatal(err)
			}
			programs(t, "the new version starts", dir, c.after)

			if err := Rollback(u.exe); err != nil {
				t.Fatal(err)
			}
			programs(t, "put back", dir, c.here)
			Cleanup(u.exe)
			same(t, "the old version serves", dir, c.here)

			u, dir = readyToInstall(t, c.here, c.archive)
			if err := u.Install(); err != nil {
				t.Fatal(err)
			}
			Cleanup(u.exe)
			same(t, "the new version serves", dir, c.after)
		})
	}
}

func TestAFailedUpdateLeavesTheOldPair(t *testing.T) {
	here := files{yoruFile: "y1", appFile: "a1", "b.dll": "d1"}
	fresh := files{yoruFile: "y2", appFile: "a2", "b.dll": "d2", "c.dll": "d2"}
	t.Run("the new version does not start", func(t *testing.T) {
		u, dir := readyToInstall(t, here, fresh)
		u.launch = func(string) error {
			programs(t, "while starting", dir, fresh)
			return errors.New("blocked")
		}
		if err := u.Install(); err == nil || !strings.Contains(err.Error(), "didn't start") {
			t.Errorf("told %v", err)
		}
		programs(t, "after", dir, here)
	})
	for _, stuck := range []string{appFile, "c.dll", yoruFile} {
		t.Run(stuck+" can't be replaced", func(t *testing.T) {
			u, dir := readyToInstall(t, here, fresh)
			blocked := stuck + ".old"
			if here[stuck] == "" {
				blocked = stuck
			}
			if err := os.MkdirAll(filepath.Join(dir, blocked, "in the way"), 0o755); err != nil {
				t.Fatal(err)
			}
			u.launch = func(string) error { t.Error("started half an update"); return nil }
			if err := u.Install(); err == nil || !strings.Contains(err.Error(), "couldn't replace") {
				t.Errorf("told %v", err)
			}
			os.RemoveAll(filepath.Join(dir, blocked))
			same(t, "after", dir, here)
		})
	}
	t.Run("the archive is cut short", func(t *testing.T) {
		u, dir := readyToInstall(t, here, files{appFile: "a2", "README.txt": "no server in here"})
		if err := u.Install(); err == nil || !strings.Contains(err.Error(), "unpacked") {
			t.Errorf("told %v", err)
		}
		same(t, "after", dir, here)
	})
}

func TestSleepingApp(t *testing.T) {
	if os.Getenv("YORU_SLEEPING_APP") != "" {
		time.Sleep(20 * time.Second)
	}
}

func TestAnAppThatStaysOpenIsReplacedAnyway(t *testing.T) {
	program, err := os.ReadFile(os.Args[0])
	if err != nil {
		t.Fatal(err)
	}
	u, dir := readyToInstall(t, files{yoruFile: "y1", appFile: string(program)}, files{yoruFile: "y2", appFile: "a2"})
	open := exec.Command(filepath.Join(dir, appFile), "-test.run=^TestSleepingApp$")
	open.Env = append(os.Environ(), "YORU_SLEEPING_APP=1")
	proc.Hide(open)
	if err := open.Start(); err != nil {
		t.Fatal(err)
	}
	ended := make(chan struct{})
	go func() {
		open.Wait()
		close(ended)
	}()
	t.Cleanup(func() {
		open.Process.Kill()
		<-ended
	})
	if err := u.Install(); err != nil {
		t.Fatal(err)
	}
	programs(t, "installed", dir, files{yoruFile: "y2", appFile: "a2"})
	select {
	case <-ended:
		t.Error("the open app was taken down")
	default:
	}
	Cleanup(u.exe)
	programs(t, "the new version serves", dir, files{yoruFile: "y2", appFile: "a2"})
	putFiles(t, dir, files{yoruFile: "y3 by hand"})
	if err := Settle(u.exe); err != nil {
		t.Fatal(err)
	}
	programs(t, "only yoru.exe replaced by hand", dir, files{yoruFile: "y3 by hand", appFile: "a2"})
	open.Process.Kill()
	<-ended
	time.Sleep(200 * time.Millisecond)
	Cleanup(u.exe)
	same(t, "the next start", dir, files{yoruFile: "y3 by hand", appFile: "a2"})
}

func TestAnUpdateCutOffHalfwayIsSettledAtTheNextStart(t *testing.T) {
	here := files{yoruFile: "y1", appFile: "a1", "b.dll": "d1"}
	fresh := files{appFile: "a2", "b.dll": "d2", "c.dll": "d2"}
	for steps := range 6 {
		dir := t.TempDir()
		exe := filepath.Join(dir, yoruFile)
		putOldFiles(t, dir, here)
		putFiles(t, dir, files{yoruFile + ".new": "y2"})
		mark := pairMark{Program: stampOf(exe + ".new")}
		for _, name := range []string{appFile, "b.dll", "c.dll"} {
			putFiles(t, dir, files{name + ".new": fresh[name]})
			mark.Files = append(mark.Files, pairFile{Name: name, Had: here[name] != "", New: stampOf(filepath.Join(dir, name+".new"))})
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
		programs(t, fmt.Sprintf("cut off after %d moves", steps), dir, here)
		Cleanup(exe)
		same(t, "cleaned up", dir, here)
	}
}

func TestFilesReplacedByHandAreLeftAlone(t *testing.T) {
	u, dir := readyToInstall(t, files{yoruFile: "y1", appFile: "a1"}, files{yoruFile: "y2", appFile: "a2"})
	if err := u.Install(); err != nil {
		t.Fatal(err)
	}
	byHand := files{yoruFile: "y3 by hand", appFile: "a3 by hand"}
	putFiles(t, dir, byHand)
	if err := Settle(u.exe); err != nil {
		t.Fatal(err)
	}
	programs(t, "after", dir, byHand)
	Cleanup(u.exe)
	same(t, "cleaned up", dir, byHand)
}

func TestAChangedMarkReachesNoOtherFile(t *testing.T) {
	dir := t.TempDir()
	exe := filepath.Join(dir, yoruFile)
	putFiles(t, dir, files{yoruFile: "y", "config.toml": "mine", "config.toml.old": "x"})
	for _, name := range []string{"config.toml", "../x.dll", `..\x.dll`, "C:x.dll", ""} {
		raw, _ := json.Marshal(pairMark{Files: []pairFile{{Name: name, New: stampOf(filepath.Join(dir, "config.toml"))}}})
		putFiles(t, dir, files{yoruFile + ".pair": string(raw)})
		if _, ok := readPair(exe); ok {
			t.Errorf("a mark that names %q was read", name)
		}
		Settle(exe)
	}
	Cleanup(exe)
	same(t, "after", dir, files{yoruFile: "y", "config.toml": "mine", "config.toml.old": "x"})
}

func TestTheWholeWayWithAnApp(t *testing.T) {
	u, dir := readyToInstall(t, files{yoruFile: "y1", appFile: "a1"}, files{yoruFile: "y2", appFile: "a2"})
	order := make(chan string, 2)
	u.WithRestart(func() { order <- "restart" })
	u.launch = func(string) error { order <- "launch"; return nil }
	if err := u.Install(); err != nil {
		t.Fatal(err)
	}
	if first, second := <-order, <-order; first != "launch" || second != "restart" {
		t.Errorf("%s, then %s", first, second)
	}
	programs(t, "after", dir, files{yoruFile: "y2", appFile: "a2"})
	if u.verifiedStaged() != "" {
		t.Error("the installed update is still offered")
	}
}

func TestAPackageIsNeverHalfReplaced(t *testing.T) {
	exe := filepath.Join(t.TempDir(), "yoru")
	if err := onePackage("darwin", exe); err != nil {
		t.Fatalf("the server alone updates itself, got %v", err)
	}
	if err := os.WriteFile(config.DesktopExe(exe), nil, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := onePackage("windows", exe); err != nil {
		t.Fatalf("on Windows the pair is replaced together, got %v", err)
	}
	for _, goos := range []string{"darwin", "linux"} {
		if err := onePackage(goos, exe); err == nil || !strings.Contains(inWords(err), "Download the new version") {
			t.Fatalf("%s: got %v", goos, err)
		}
	}
}
