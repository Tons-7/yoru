//go:build !windows

package shortcut

import (
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"runtime"
	"strings"
)

func signInFile() (string, error) {
	if runtime.GOOS == "darwin" {
		home, err := os.UserHomeDir()
		return filepath.Join(home, "Library", "LaunchAgents", "app.yoru.plist"), err
	}
	dir, err := os.UserConfigDir()
	return filepath.Join(dir, "autostart", "yoru.desktop"), err
}

func signInEntry(exe string) string {
	if runtime.GOOS == "darwin" {
		esc := strings.NewReplacer("&", "&amp;", "<", "&lt;", ">", "&gt;").Replace(exe)
		return fmt.Sprintf(`<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key><string>app.yoru</string>
	<key>ProgramArguments</key><array><string>%s</string><string>%s</string></array>
	<key>RunAtLoad</key><true/>
</dict>
</plist>
`, esc, TrayArg)
	}
	quoted := strings.NewReplacer(`\`, `\\`, `"`, `\"`, "`", "\\`", `$`, `\$`).Replace(exe)
	field := strings.NewReplacer(`\`, `\\`, `%`, `%%`).Replace(quoted)
	return fmt.Sprintf("[Desktop Entry]\nType=Application\nName=Yoru\nExec=\"%s\" %s\nX-GNOME-Autostart-enabled=true\n", field, TrayArg)
}

func entryExe(entry string) string {
	var exe string
	if runtime.GOOS == "darwin" {
		_, rest, _ := strings.Cut(entry, "<array><string>")
		exe, _, _ = strings.Cut(rest, "</string>")
		exe = strings.NewReplacer("&lt;", "<", "&gt;", ">", "&amp;", "&").Replace(exe)
	} else {
		_, rest, _ := strings.Cut(entry, "\nExec=\"")
		field, _, _ := strings.Cut(rest, "\" "+TrayArg+"\n")
		quoted := strings.NewReplacer(`\\`, `\`, `%%`, `%`).Replace(field)
		exe = strings.NewReplacer(`\\`, `\`, `\"`, `"`, "\\`", "`", `\$`, `$`).Replace(quoted)
	}
	if exe == "" || signInEntry(exe) != entry {
		return ""
	}
	return exe
}

func registered() string {
	path, err := signInFile()
	if err != nil {
		return ""
	}
	b, _ := os.ReadFile(path)
	return string(b)
}

func AtSignIn(exe string) (bool, error) {
	path, err := signInFile()
	if err != nil {
		return false, err
	}
	b, err := os.ReadFile(path)
	if errors.Is(err, fs.ErrNotExist) {
		return false, nil
	}
	return err == nil && string(b) == signInEntry(exe), err
}

func FollowMove(exe string) (bool, error) { return follow(exe, stale) }

func Moved(from, to string) error {
	_, err := follow(to, func(named string) bool { return named == from })
	return err
}

func follow(exe string, left func(string) bool) (bool, error) {
	path, err := signInFile()
	if err != nil {
		return false, err
	}
	b, err := os.ReadFile(path)
	if err != nil || !left(entryExe(string(b))) {
		return false, nil
	}
	return true, os.WriteFile(path, []byte(signInEntry(exe)), 0o644)
}

func SetAtSignIn(exe string, on bool) error {
	path, err := signInFile()
	if err != nil {
		return err
	}
	if !on {
		if b, err := os.ReadFile(path); errors.Is(err, fs.ErrNotExist) || err == nil && string(b) != signInEntry(exe) && !stale(entryExe(string(b))) {
			return nil
		}
		return os.Remove(path)
	}
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		return err
	}
	return os.WriteFile(path, []byte(signInEntry(exe)), 0o644)
}
