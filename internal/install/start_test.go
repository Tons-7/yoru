package install

import (
	"archive/zip"
	"fmt"
	"os"
	"path/filepath"
	"testing"
)

func TestRelaunchForwardsTheWindowChoice(t *testing.T) {
	for _, tc := range []struct {
		current []string
		want    []string
	}{
		{nil, []string{"--wait-for", "42"}},
		{[]string{"--no-window", "--other"}, []string{"--wait-for", "42", "--no-window", "--other"}},
		{[]string{"--wait-for", "7", "--no-window"}, []string{"--wait-for", "42", "--no-window"}},
		{[]string{"--tray"}, []string{"--wait-for", "42"}},
	} {
		got := ArgsAfter(42, tc.current)
		if fmt.Sprint(got) != fmt.Sprint(tc.want) {
			t.Errorf("ArgsAfter(42, %v) = %v, want %v", tc.current, got, tc.want)
		}
	}
}

func TestRelaunchKeepsTheOutputItWasStartedWith(t *testing.T) {
	cmd := Relaunch(filepath.Join(t.TempDir(), yoruFile), ArgsAfter(42, nil))
	if cmd.Stdout != os.Stdout || cmd.Stderr != os.Stderr {
		t.Errorf("writes to %v and %v, want the parent's", cmd.Stdout, cmd.Stderr)
	}
	if len(cmd.Args) < 3 || cmd.Args[1] != "--wait-for" {
		t.Errorf("args = %v, want it to wait for this process", cmd.Args)
	}
	if cmd.Dir != filepath.Dir(cmd.Path) {
		t.Errorf("dir = %q, want the program's own folder", cmd.Dir)
	}
}

func TestSwapRestoresTheOldProgramWhenTheNewOneCannotMoveIn(t *testing.T) {
	dir := t.TempDir()
	exe := filepath.Join(dir, "yoru.exe")
	os.WriteFile(exe, []byte("old"), 0o755)
	if err := swap(exe, filepath.Join(dir, "missing.new")); err == nil {
		t.Fatal("swapped without a new program")
	}
	if got, _ := os.ReadFile(exe); string(got) != "old" {
		t.Errorf("the program is %q after a failed swap", got)
	}
}

func TestTheProgramIsFoundInsideTheArchive(t *testing.T) {
	want := yoruFile
	for name, c := range map[string]struct {
		files map[string]string
		ok    bool
	}{
		"at the top":        {map[string]string{want: "program", "README.txt": "x"}, true},
		"in a folder":       {map[string]string{"yoru/" + want: "program"}, true},
		"missing":           {map[string]string{"README.txt": "x", "other.exe": "y"}, false},
		"only its folder":   {map[string]string{want + "/": ""}, false},
		"only a like name":  {map[string]string{"not" + want: "z"}, false},
		"an empty archive":  {nil, false},
		"a folder's readme": {map[string]string{want + "/README.txt": "x"}, false},
	} {
		dir := t.TempDir()
		archive := filepath.Join(dir, "a.zip")
		f, _ := os.Create(archive)
		w := zip.NewWriter(f)
		for n, body := range c.files {
			e, _ := w.Create(n)
			e.Write([]byte(body))
		}
		w.Close()
		f.Close()
		exe := filepath.Join(dir, want)
		_, err := unpack(archive, exe)
		if (err == nil) != c.ok {
			t.Errorf("%s: %v", name, err)
		}
		if b, _ := os.ReadFile(exe + ".new"); c.ok && string(b) != "program" || !c.ok && b != nil {
			t.Errorf("%s: wrote %q", name, b)
		}
	}
	if _, err := unpack(filepath.Join(t.TempDir(), "none.zip"), filepath.Join(t.TempDir(), "x")); err == nil {
		t.Error("a missing archive unpacked")
	}
}
