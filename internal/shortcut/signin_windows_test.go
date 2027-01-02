package shortcut

import (
	"fmt"
	"os"
	"path/filepath"
	"testing"

	"golang.org/x/sys/windows/registry"
)

var entryFor = signInCommand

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
	if got := OtherAtSignIn(`D:\elsewhere\yoru.exe`); got != exe {
		t.Errorf("the other copy that starts is %q, want %q", got, exe)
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
	if got := OtherAtSignIn(`D:\elsewhere\yoru.exe`); got != "" {
		t.Errorf("disabled in Task Manager, yet %q is said to start", got)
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

	if err := SetAtSignIn(moved, true); err != nil {
		t.Fatal(err)
	}
	if k, _, err = registry.CreateKey(registry.CURRENT_USER, approvedKey, registry.SET_VALUE); err != nil {
		t.Fatal(err)
	}
	k.SetBinaryValue(runName, []byte{3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0})
	k.Close()
	if did, err := FollowMove(exe); !did || err != nil {
		t.Fatalf("the entry of a moved Yoru was left alone: %v %v", did, err)
	}
	if on, _ := AtSignIn(exe); on {
		t.Error("following the move turned on what Task Manager had turned off")
	}
	if a, err := registry.OpenKey(registry.CURRENT_USER, approvedKey, registry.SET_VALUE); err == nil {
		a.DeleteValue(runName)
		a.Close()
	}
	if on, _ := AtSignIn(exe); !on {
		t.Error("the entry does not name the new place")
	}
	other := filepath.Join(t.TempDir(), "yoru.exe")
	if did, err := FollowMove(other); did || err != nil {
		t.Errorf("another copy took over an entry that still works: %v %v", did, err)
	}
	if err := Moved(other, moved); err != nil {
		t.Fatal(err)
	}
	if on, _ := AtSignIn(exe); !on {
		t.Error("the move of another copy changed this one's entry")
	}
	if err := Moved(exe, other); err != nil {
		t.Fatal(err)
	}
	if on, _ := AtSignIn(other); !on {
		t.Error("the entry still names the place before the move")
	}
}
