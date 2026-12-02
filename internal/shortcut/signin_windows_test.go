package shortcut

import (
	"fmt"
	"os"
	"path/filepath"
	"testing"

	"golang.org/x/sys/windows/registry"
)

func TestAtSignInFollowsTheStartupList(t *testing.T) {
	base := fmt.Sprintf(`Software\yoru-test-%d`, os.Getpid())
	oldRun, oldApproved := runKey, approvedKey
	runKey, approvedKey = base+`\Run`, base+`\Approved`
	t.Cleanup(func() {
		runKey, approvedKey = oldRun, oldApproved
		registry.DeleteKey(registry.CURRENT_USER, base+`\Run`)
		registry.DeleteKey(registry.CURRENT_USER, base+`\Approved`)
		registry.DeleteKey(registry.CURRENT_USER, base)
	})
	exe := filepath.Join(t.TempDir(), "yoru.exe")
	if err := os.WriteFile(exe, nil, 0o644); err != nil {
		t.Fatal(err)
	}

	if on, _ := AtSignIn(exe); on {
		t.Fatal("on before it was set")
	}
	if err := SetAtSignIn(exe, true); err != nil {
		t.Fatal(err)
	}
	if on, _ := AtSignIn(exe); !on {
		t.Fatal("off after turning it on")
	}
	if on, _ := AtSignIn(`D:\elsewhere\yoru.exe`); on {
		t.Error("an entry for another copy counted as this one's")
	}

	k, _, err := registry.CreateKey(registry.CURRENT_USER, approvedKey, registry.SET_VALUE)
	if err != nil {
		t.Fatal(err)
	}
	k.SetBinaryValue(runName, []byte{3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0})
	k.Close()
	if on, _ := AtSignIn(exe); on {
		t.Error("disabled in Task Manager, yet on")
	}
	if err := SetAtSignIn(exe, true); err != nil {
		t.Fatal(err)
	}
	if on, _ := AtSignIn(exe); !on {
		t.Error("turning it on again didn't undo Task Manager's Disable")
	}
	if err := SetAtSignIn(`D:\elsewhere\yoru.exe`, false); err != nil {
		t.Fatal(err)
	}
	if on, _ := AtSignIn(exe); !on {
		t.Error("turning it off in another copy removed this one's entry")
	}
	if err := SetAtSignIn(exe, false); err != nil {
		t.Fatal(err)
	}
	if on, _ := AtSignIn(exe); on {
		t.Error("still on after turning it off")
	}
	if err := SetAtSignIn(exe, false); err != nil {
		t.Errorf("turning it off twice: %v", err)
	}

	moved := filepath.Join(t.TempDir(), "gone", "yoru.exe")
	if err := SetAtSignIn(moved, true); err != nil {
		t.Fatal(err)
	}
	if err := SetAtSignIn(exe, false); err != nil {
		t.Fatal(err)
	}
	if on, _ := AtSignIn(moved); on {
		t.Error("an entry for a copy that no longer exists stayed behind")
	}
}
