package shortcut

import (
	"os"
	"path/filepath"
	"testing"
)

func TestTheStartMenuOpensTheAppBesideYoru(t *testing.T) {
	menu, was := t.TempDir(), programsDir
	programsDir = func() (string, error) { return menu, nil }
	t.Cleanup(func() { programsDir = was })
	dir, err := filepath.EvalSymlinks(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	exe, app := filepath.Join(dir, "yoru.exe"), filepath.Join(dir, "yoru-desktop.exe")
	link := filepath.Join(menu, "Yoru.lnk")
	put := func(path string) {
		t.Helper()
		if err := os.WriteFile(path, nil, 0o644); err != nil {
			t.Fatal(err)
		}
	}
	opens := func(want string) {
		t.Helper()
		if got, err := readLink(link); err != nil || got != want {
			t.Errorf("the entry opens %q, %v, want %q", got, err, want)
		}
		if !InStartMenu(exe) || OtherInStartMenu(exe) != "" {
			t.Error("the entry doesn't count as this Yoru's")
		}
	}
	follows := func(want bool) {
		t.Helper()
		if did, err := FollowMoveInStartMenu(exe); did != want || err != nil {
			t.Errorf("the entry changed: %v, %v, want %v", did, err, want)
		}
	}
	put(exe)
	if err := SetInStartMenu(exe, true); err != nil {
		t.Fatal(err)
	}
	opens(exe)
	follows(false)
	put(app)
	opens(exe)
	follows(true)
	opens(app)
	follows(false)
	if err := os.Remove(app); err != nil {
		t.Fatal(err)
	}
	follows(true)
	opens(exe)
	put(app)
	if err := SetInStartMenu(exe, true); err != nil {
		t.Fatal(err)
	}
	opens(app)
	if err := SetInStartMenu(exe, false); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(link); err == nil {
		t.Error("the entry is still there after turning it off")
	}
	follows(false)
}

func TestTheStartMenuEntryIsWrittenAndRemoved(t *testing.T) {
	menu, was := t.TempDir(), programsDir
	programsDir = func() (string, error) { return menu, nil }
	t.Cleanup(func() { programsDir = was })
	copyIn := func(name string) string {
		real, err := filepath.EvalSymlinks(t.TempDir())
		if err != nil {
			t.Fatal(err)
		}
		dir := filepath.Join(real, name)
		if err := os.Mkdir(dir, 0o755); err != nil {
			t.Fatal(err)
		}
		exe := filepath.Join(dir, "yoru.exe")
		if err := os.WriteFile(exe, nil, 0o644); err != nil {
			t.Fatal(err)
		}
		return exe
	}
	exe, other := copyIn("夜 100% é"), copyIn("old")
	link := filepath.Join(menu, "Yoru.lnk")
	set := func(exe string, on bool) {
		t.Helper()
		if err := SetInStartMenu(exe, on); err != nil {
			t.Fatal(err)
		}
	}

	if InStartMenu(exe) || OtherInStartMenu(exe) != "" {
		t.Fatal("there before it was added")
	}
	set(exe, false)
	set(exe, true)
	if !InStartMenu(exe) {
		t.Fatal("not there after adding it")
	}
	if got, err := readLink(link); err != nil || got != exe {
		t.Errorf("the entry opens %q, %v, want %q", got, err, exe)
	}
	if InStartMenu(other) {
		t.Error("another copy's entry counts as this one's")
	}
	if got := OtherInStartMenu(other); got != exe {
		t.Errorf("the other copy is %q, want %q", got, exe)
	}
	set(other, false)
	if !InStartMenu(exe) {
		t.Error("turning it off in another copy removed this one's entry")
	}
	if did, err := FollowMoveInStartMenu(other); did || err != nil {
		t.Errorf("another copy took over an entry that still works: %v %v", did, err)
	}

	if err := os.Remove(exe); err != nil {
		t.Fatal(err)
	}
	if InStartMenu(exe) {
		t.Error("an entry that opens nothing counts as there")
	}
	if did, err := FollowMoveInStartMenu(other); !did || err != nil {
		t.Errorf("the entry of a moved Yoru was left alone: %v %v", did, err)
	}
	if !InStartMenu(other) {
		t.Error("the entry does not open the new place")
	}
	set(other, false)
	if _, err := os.Stat(link); err == nil {
		t.Error("the entry is still there after turning it off")
	}
	if did, err := FollowMoveInStartMenu(other); did || err != nil {
		t.Errorf("made an entry nobody asked for: %v %v", did, err)
	}
}
