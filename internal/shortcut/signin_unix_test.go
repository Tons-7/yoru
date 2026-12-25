//go:build !windows

package shortcut

import (
	"encoding/xml"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
)

func TestTheSignInEntryNamesTheProgramSafely(t *testing.T) {
	for _, exe := range []string{"/opt/yoru/yoru", `/home/a b/My "Yoru" $5 100%/ya\ru`, "/tmp/a`b & <c>/yoru"} {
		entry := signInEntry(exe)
		if runtime.GOOS == "darwin" {
			d := xml.NewDecoder(strings.NewReader(entry))
			d.Strict = true
			var texts []string
			for {
				tok, err := d.Token()
				if tok == nil {
					break
				}
				if err != nil {
					t.Fatalf("%s: %v", exe, err)
				}
				if c, ok := tok.(xml.CharData); ok && strings.TrimSpace(string(c)) != "" {
					texts = append(texts, string(c))
				}
			}
			if !strings.Contains(strings.Join(texts, "\n"), exe) {
				t.Errorf("%s is not in the entry: %q", exe, texts)
			}
			continue
		}
		_, line, _ := strings.Cut(entry, "Exec=")
		line, _, _ = strings.Cut(line, "\n")
		if got := launched(line); len(got) != 2 || got[0] != exe || got[1] != TrayArg {
			t.Errorf("%s would be started as %q from %s", exe, got, line)
		}
	}
}

func launched(exec string) []string {
	text := strings.NewReplacer(`\\`, `\`).Replace(exec)
	var out []string
	var word strings.Builder
	quoted, escaped, started := false, false, false
	for _, r := range text {
		switch {
		case escaped:
			word.WriteRune(r)
			escaped = false
		case quoted && r == '\\':
			escaped = true
		case r == '"':
			quoted, started = !quoted, true
		case r == ' ' && !quoted:
			if started {
				out = append(out, word.String())
				word.Reset()
				started = false
			}
		default:
			word.WriteRune(r)
			started = true
		}
	}
	if started {
		out = append(out, word.String())
	}
	for i := range out {
		out[i] = strings.ReplaceAll(out[i], "%%", "%")
	}
	return out
}

var entryFor = signInEntry

func TestSignInEntryIsWrittenAndRemoved(t *testing.T) {
	home := t.TempDir()
	t.Setenv("HOME", home)
	t.Setenv("XDG_CONFIG_HOME", filepath.Join(home, ".config"))
	exe := filepath.Join(home, "yoru")
	if err := os.WriteFile(exe, nil, 0o755); err != nil {
		t.Fatal(err)
	}
	other := filepath.Join(home, "elsewhere")
	if err := os.WriteFile(other, nil, 0o755); err != nil {
		t.Fatal(err)
	}
	if on, err := AtSignIn(exe); on || err != nil {
		t.Fatalf("before: %v %v", on, err)
	}
	if err := SetAtSignIn(exe, true); err != nil {
		t.Fatal(err)
	}
	if on, err := AtSignIn(exe); !on || err != nil {
		t.Fatalf("set: %v %v", on, err)
	}
	if on, _ := AtSignIn(other); on {
		t.Error("another copy's entry counts as this one's")
	}
	if got := OtherAtSignIn(other); got != exe {
		t.Errorf("the other copy that starts is %q, want %q", got, exe)
	}
	if err := SetAtSignIn(other, false); err != nil {
		t.Fatal(err)
	}
	if on, _ := AtSignIn(exe); !on {
		t.Error("turning it off in another copy removed this one's entry")
	}
	for range 2 {
		if err := SetAtSignIn(exe, false); err != nil {
			t.Fatal(err)
		}
	}
	path, _ := signInFile()
	if _, err := os.Stat(path); err == nil {
		t.Error("the entry is still there")
	}

	for _, moved := range []string{"/gone/yoru", `/gone/My "Yoru" $5 100%/ya\ru`, "/gone/a`b & <c>/yoru"} {
		if got := entryExe(signInEntry(moved)); got != moved {
			t.Errorf("read %q back as %q", moved, got)
		}
		if err := SetAtSignIn(moved, true); err != nil {
			t.Fatal(err)
		}
		if err := SetAtSignIn(exe, false); err != nil {
			t.Fatal(err)
		}
		if _, err := os.Stat(path); err == nil {
			t.Errorf("an entry for %s, which no longer exists, stayed behind", moved)
		}
	}

	if did, err := FollowMove(exe); did || err != nil {
		t.Errorf("made an entry nobody asked for: %v %v", did, err)
	}
	if err := SetAtSignIn("/gone/yoru", true); err != nil {
		t.Fatal(err)
	}
	if did, err := FollowMove(exe); !did || err != nil {
		t.Errorf("the entry of a moved Yoru was left alone: %v %v", did, err)
	}
	if on, _ := AtSignIn(exe); !on {
		t.Error("the entry does not name the new place")
	}
	if did, err := FollowMove(other); did || err != nil {
		t.Errorf("another copy took over an entry that still works: %v %v", did, err)
	}
}
