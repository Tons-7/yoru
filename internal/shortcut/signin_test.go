package shortcut

import (
	"os"
	"path/filepath"
	"testing"
)

func TestAnotherCopyThatStartsIsNamed(t *testing.T) {
	dir := t.TempDir()
	mine, other := filepath.Join(dir, "yoru"), filepath.Join(dir, "old yoru")
	for _, exe := range []string{mine, other} {
		if err := os.WriteFile(exe, nil, 0o755); err != nil {
			t.Fatal(err)
		}
	}
	for name, c := range map[string]struct{ entry, want string }{
		"nothing starts":        {"", ""},
		"this copy":             {entryFor(mine), ""},
		"another copy":          {entryFor(other), other},
		"a copy that is gone":   {entryFor(filepath.Join(dir, "gone")), ""},
		"not one of Yoru's own": {"something else", ""},
	} {
		if got := otherIn(c.entry, mine); got != c.want {
			t.Errorf("%s: %q, want %q", name, got, c.want)
		}
	}
}
