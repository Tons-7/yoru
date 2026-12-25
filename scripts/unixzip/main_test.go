package main

import (
	"archive/zip"
	"encoding/xml"
	"io"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestTheAppSaysWhyItLooksAtTheNetwork(t *testing.T) {
	dec := xml.NewDecoder(strings.NewReader(infoPlist))
	keys := map[string]string{}
	key, element := "", ""
	for {
		token, err := dec.Token()
		if err == io.EOF {
			break
		}
		if err != nil {
			t.Fatal(err)
		}
		switch tok := token.(type) {
		case xml.StartElement:
			element = tok.Name.Local
		case xml.EndElement:
			element = ""
		case xml.CharData:
			switch element {
			case "key":
				key = string(tok)
			case "string":
				keys[key] = string(tok)
			}
		}
	}
	if keys["CFBundleExecutable"] != "yoru" || !strings.Contains(keys["NSLocalNetworkUsageDescription"], "router") {
		t.Errorf("Info.plist says %v", keys)
	}
	if keys["LSMinimumSystemVersion"] != "13.0" {
		t.Errorf("the app says macOS %s is enough; Go 1.27 needs 13.0", keys["LSMinimumSystemVersion"])
	}
}

func TestZipKeepsModesAndBuildsTheApp(t *testing.T) {
	dir := t.TempDir()
	bin := filepath.Join(dir, "yoru")
	png := filepath.Join(dir, "icon.png")
	for _, p := range []string{bin, png} {
		if err := os.WriteFile(p, []byte("data"), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	out := filepath.Join(dir, "app.zip")
	if err := write(out, []entry{
		{"Yoru.app/Contents/MacOS/yoru", []byte("data"), 0o755},
		{"Yoru.app/Contents/Info.plist", []byte(infoPlist), 0o644},
		{"Yoru.app/Contents/Resources/yoru.icns", icns([]byte("png")), 0o644},
	}); err != nil {
		t.Fatal(err)
	}
	r, err := zip.OpenReader(out)
	if err != nil {
		t.Fatal(err)
	}
	defer r.Close()
	modes := map[string]os.FileMode{}
	for _, f := range r.File {
		modes[f.Name] = f.Mode()
	}
	if modes["Yoru.app/Contents/MacOS/yoru"].Perm() != 0o755 {
		t.Errorf("program mode %v, want 0755", modes["Yoru.app/Contents/MacOS/yoru"])
	}
	if modes["Yoru.app/Contents/Info.plist"].Perm() != 0o644 {
		t.Errorf("plist mode %v", modes["Yoru.app/Contents/Info.plist"])
	}
	if got := icns([]byte("png")); string(got[:4]) != "icns" || len(got) != 19 || string(got[8:12]) != "ic09" {
		t.Errorf("icns = %q", got)
	}
}
