package deps

import (
	"archive/tar"
	"bytes"
	"compress/gzip"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/ulikunitz/xz"
)

func site(t *testing.T, h http.HandlerFunc) *Manager {
	t.Helper()
	srv := httptest.NewServer(h)
	t.Cleanup(srv.Close)
	m := New(t.TempDir(), slog.New(slog.DiscardHandler))
	m.github, m.gyan = srv.URL, srv.URL
	return m
}

func TestWhichBuildsArePicked(t *testing.T) {
	digest := "sha256:" + strings.Repeat("a", 64)
	m := site(t, func(w http.ResponseWriter, r *http.Request) {
		switch r.URL.Path {
		case "/repos/shinchiro/mpv-winbuild-cmake/releases/latest":
			fmt.Fprintf(w, `{"tag_name":"20261101","assets":[
				{"name":"mpv-dev-x86_64-20261101-git-abc1234.7z","browser_download_url":"dev","digest":%[1]q},
				{"name":"mpv-x86_64-v3-20261101-git-abc1234.7z","browser_download_url":"v3","digest":%[1]q},
				{"name":"mpv-x86_64-20261101-git-abc1234.7z","browser_download_url":"plain","digest":%[1]q}]}`, digest)
		case "/repos/bloc97/Anime4K/releases/latest":
			io.WriteString(w, `{"tag_name":"v4.0.1","assets":[{"name":"notes.txt","browser_download_url":"n"},{"name":"Anime4K_v4.0.zip","browser_download_url":"zip"}]}`)
		case "/repos/BtbN/FFmpeg-Builds/releases/tags/latest":
			fmt.Fprintf(w, `{"tag_name":"latest","assets":[
				{"name":"ffmpeg-n9.1-latest-win64-gpl-shared-9.1.zip","browser_download_url":"gpl","digest":%[1]q},
				{"name":"ffmpeg-n9.1-latest-win64-lgpl-9.1.zip","browser_download_url":"static","digest":%[1]q},
				{"name":"ffmpeg-n9.1-latest-win64-lgpl-shared-9.1.zip","browser_download_url":"right","digest":%[1]q}]}`, digest)
		case "/release-version":
			io.WriteString(w, "8.0\n")
		case "/ffmpeg-release-full.7z.sha256":
			io.WriteString(w, strings.Repeat("b", 64))
		default:
			http.NotFound(w, r)
		}
	})
	mpv, err := mpvBuild(t.Context(), m)
	if err != nil || mpv.URL != "plain" || mpv.Version != "20261101-git-abc1234" || mpv.Digest != strings.Repeat("a", 64) {
		t.Errorf("mpv %+v, %v", mpv, err)
	}
	player, err := playerBuild(t.Context(), m)
	if err != nil || player.URL != "right" || player.Version != "9.1" || player.Digest != strings.Repeat("a", 64) {
		t.Errorf("player %+v, %v", player, err)
	}
	shaders, err := resolveAnime4K(t.Context(), m)
	if err != nil || shaders.URL != "zip" || shaders.Version != "4.0.1" || shaders.Digest != anime4kSums["v4.0.1"] {
		t.Errorf("anime4k %+v, %v", shaders, err)
	}
	ffmpeg, err := resolveFfmpegWindows(t.Context(), m)
	if err != nil || ffmpeg.Version != "8.0" || ffmpeg.Digest != strings.Repeat("b", 64) || !strings.HasSuffix(ffmpeg.URL, "/ffmpeg-release-full.7z") {
		t.Errorf("ffmpeg %+v, %v", ffmpeg, err)
	}
	only, err := resolveFfmpegWindows(context.WithValue(t.Context(), versionOnlyKey{}, true), m)
	if err != nil || only.Version != "8.0" || only.Digest != "" {
		t.Errorf("version only: %+v, %v", only, err)
	}

	empty := site(t, func(w http.ResponseWriter, _ *http.Request) { io.WriteString(w, `{"tag_name":"v1","assets":[]}`) })
	if _, err := mpvBuild(t.Context(), empty); err == nil {
		t.Error("mpv came from a release with no build")
	}
	if _, err := resolveAnime4K(t.Context(), empty); err == nil {
		t.Error("Anime4K came from a release with no zip")
	}
	down := site(t, func(w http.ResponseWriter, _ *http.Request) { w.WriteHeader(http.StatusForbidden) })
	if _, err := mpvBuild(t.Context(), down); err == nil || !strings.Contains(err.Error(), "403") {
		t.Errorf("mpv with GitHub refusing: %v", err)
	}
	if _, err := resolveFfmpegWindows(t.Context(), down); err == nil || !strings.Contains(err.Error(), "403") {
		t.Errorf("ffmpeg with the site refusing: %v", err)
	}
}

func TestThePlayerComesFromAnOlderBuildOnceTheNewestDropsIt(t *testing.T) {
	kept := ""
	m := site(t, func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/repos/BtbN/FFmpeg-Builds/releases" {
			io.WriteString(w, "["+kept+"]")
			return
		}
		io.WriteString(w, `{"tag_name":"latest","assets":[{"name":"ffmpeg-n9.3-latest-win64-lgpl-shared-9.3.zip","browser_download_url":"newer"}]}`)
	})
	if _, err := playerBuild(t.Context(), m); err == nil || !strings.Contains(err.Error(), "ffmpeg-n9.1") {
		t.Errorf("with no build anywhere: %v", err)
	}
	digest := "sha256:" + strings.Repeat("a", 64)
	kept = fmt.Sprintf(`{"tag_name":"autobuild-3","assets":[{"name":"ffmpeg-n9.3-1-gabc-win64-lgpl-shared-9.3.zip","browser_download_url":"newer","digest":%[1]q}]},
		{"tag_name":"autobuild-2","assets":[
			{"name":"ffmpeg-n9.1-20-gabc-win64-gpl-shared-9.1.zip","browser_download_url":"gpl","digest":%[1]q},
			{"name":"ffmpeg-n9.1-20-gabc-winarm64-lgpl-shared-9.1.zip","browser_download_url":"arm","digest":%[1]q},
			{"name":"ffmpeg-n9.1-20-gabc-win64-lgpl-shared-9.1.zip","browser_download_url":"right","digest":%[1]q}]},
		{"tag_name":"autobuild-1","assets":[{"name":"ffmpeg-n9.1-10-gabc-win64-lgpl-shared-9.1.zip","browser_download_url":"old","digest":%[1]q}]}`, digest)
	player, err := playerBuild(t.Context(), m)
	if err != nil || player.URL != "right" || player.Version != "9.1" || player.Digest != strings.Repeat("a", 64) {
		t.Errorf("player %+v, %v", player, err)
	}
}

func TestCloudflaredIsPinnedForEverySystem(t *testing.T) {
	for system, a := range cloudflaredAssets {
		if raw, err := hex.DecodeString(a.digest); err != nil || len(raw) != 32 {
			t.Errorf("%s: digest %q", system, a.digest)
		}
		if !strings.HasPrefix(a.name, "cloudflared-") {
			t.Errorf("%s: asset %q", system, a.name)
		}
	}
	if cloudflaredAssets["windows/arm64"] != cloudflaredAssets["windows/amd64"] {
		t.Error("Windows on ARM should run the amd64 build; Cloudflare makes no other")
	}
	for _, system := range []string{"darwin/arm64", "darwin/amd64", "linux/amd64", "linux/arm64", "windows/amd64"} {
		if cloudflaredAssets[system].name == "" {
			t.Errorf("no build for %s", system)
		}
	}
	rel, err := resolveCloudflared(t.Context(), nil)
	if err != nil || rel.Version != CloudflaredVersion || rel.Archive != strings.HasSuffix(rel.URL, ".tgz") ||
		!strings.HasPrefix(rel.URL, "https://github.com/cloudflare/cloudflared/releases/download/"+CloudflaredVersion+"/") {
		t.Errorf("%+v, %v", rel, err)
	}
}

func tarOf(t *testing.T, entries map[string]string) []byte {
	t.Helper()
	var buf bytes.Buffer
	w := tar.NewWriter(&buf)
	for name, body := range entries {
		if strings.HasSuffix(name, "/") {
			w.WriteHeader(&tar.Header{Name: name, Typeflag: tar.TypeDir, Mode: 0o755})
			continue
		}
		w.WriteHeader(&tar.Header{Name: name, Mode: 0o644, Size: int64(len(body))})
		w.Write([]byte(body))
	}
	w.WriteHeader(&tar.Header{Name: "link", Typeflag: tar.TypeSymlink, Linkname: "/etc/passwd"})
	w.Close()
	return buf.Bytes()
}

func TestTarArchivesUnpackWithoutOtherPrograms(t *testing.T) {
	files := map[string]string{"pack/": "", "pack/bin/ffmpeg": "the program", "pack/doc/readme.txt": "not wanted"}
	raw := tarOf(t, files)
	for ext, pack := range map[string]func(io.Writer) io.WriteCloser{
		".tar.gz": func(w io.Writer) io.WriteCloser { return gzip.NewWriter(w) },
		".tgz":    func(w io.Writer) io.WriteCloser { return gzip.NewWriter(w) },
		".tar.xz": func(w io.Writer) io.WriteCloser {
			x, err := xz.NewWriter(w)
			if err != nil {
				t.Fatal(err)
			}
			return x
		},
	} {
		dir := t.TempDir()
		archive := filepath.Join(dir, "a"+ext)
		var buf bytes.Buffer
		w := pack(&buf)
		w.Write(raw)
		w.Close()
		os.WriteFile(archive, buf.Bytes(), 0o644)
		out := filepath.Join(dir, "out")
		if err := extract(t.Context(), archive, out, func(name string) bool { return strings.HasSuffix(name, "ffmpeg") }); err != nil {
			t.Fatalf("%s: %v", ext, err)
		}
		if got, err := os.ReadFile(filepath.Join(out, "pack", "bin", "ffmpeg")); err != nil || string(got) != "the program" {
			t.Errorf("%s: %q, %v", ext, got, err)
		}
		for _, unwanted := range []string{filepath.Join("pack", "doc", "readme.txt"), "link"} {
			if _, err := os.Lstat(filepath.Join(out, unwanted)); err == nil {
				t.Errorf("%s: %s was unpacked", ext, unwanted)
			}
		}
		os.WriteFile(archive, buf.Bytes()[:buf.Len()/2], 0o644)
		if err := extract(t.Context(), archive, filepath.Join(dir, "half"), nil); err == nil {
			t.Errorf("%s: half an archive unpacked", ext)
		}
	}

	dir := t.TempDir()
	var buf bytes.Buffer
	w := gzip.NewWriter(&buf)
	w.Write(tarOf(t, map[string]string{"../escaped.txt": "nope"}))
	w.Close()
	evil := filepath.Join(dir, "evil.tar.gz")
	os.WriteFile(evil, buf.Bytes(), 0o644)
	if err := extract(t.Context(), evil, filepath.Join(dir, "out"), nil); err == nil {
		t.Error("an entry outside the folder was accepted")
	}
	if _, err := os.Stat(filepath.Join(dir, "escaped.txt")); err == nil {
		t.Error("an entry was written outside the folder")
	}
	other := filepath.Join(dir, "a.rar")
	os.WriteFile(other, []byte("x"), 0o644)
	if err := extract(t.Context(), other, filepath.Join(dir, "rar"), nil); err == nil {
		t.Error("an unknown archive was accepted")
	}
}

func TestASetOfFilesIsReplacedWholeOrNotAtAll(t *testing.T) {
	dir := t.TempDir()
	write := func(name, body string) string {
		p := filepath.Join(dir, name)
		if err := os.WriteFile(p, []byte(body), 0o644); err != nil {
			t.Fatal(err)
		}
		return p
	}
	read := func(name string) string { b, _ := os.ReadFile(filepath.Join(dir, name)); return string(b) }
	a, b := write("a", "old a"), write("b", "old b")
	if err := installAll([]move{{write("a1", "new a"), a}, {write("b1", "new b"), b}, {write("c1", "new c"), filepath.Join(dir, "c")}}); err != nil {
		t.Fatal(err)
	}
	if read("a") != "new a" || read("b") != "new b" || read("c") != "new c" {
		t.Fatalf("%q %q %q", read("a"), read("b"), read("c"))
	}

	stuck := filepath.Join(dir, "stuck")
	os.MkdirAll(filepath.Join(stuck+".old", "full"), 0o755)
	os.WriteFile(stuck, []byte("old stuck"), 0o644)
	for name, moves := range map[string][]move{
		"a file that cannot be swapped": {{write("a2", "newer a"), a}, {write("d1", "new d"), filepath.Join(dir, "d")}, {write("s1", "new stuck"), stuck}},
		"a file that is missing":        {{write("a3", "newest a"), a}, {filepath.Join(dir, "nowhere"), b}},
	} {
		if err := installAll(moves); err == nil {
			t.Fatalf("%s: reported success", name)
		}
		if read("a") != "new a" || read("b") != "new b" || read("stuck") != "old stuck" {
			t.Errorf("%s: left %q %q %q", name, read("a"), read("b"), read("stuck"))
		}
		if _, err := os.Stat(filepath.Join(dir, "d")); err == nil {
			t.Errorf("%s: a new file stayed behind", name)
		}
		if left, _ := filepath.Glob(filepath.Join(dir, "*.new")); len(left) != 0 {
			t.Errorf("%s: left %v", name, left)
		}
	}
}

func TestTwoFilesWithOneNameInstallOnce(t *testing.T) {
	dir := t.TempDir()
	write := func(name, body string) string {
		p := filepath.Join(dir, name)
		if err := os.WriteFile(p, []byte(body), 0o644); err != nil {
			t.Fatal(err)
		}
		return p
	}
	dest := write("x.glsl", "old")
	if err := installAll([]move{{write("one", "first"), dest}, {write("two", "second"), dest}}); err != nil {
		t.Fatal(err)
	}
	if got, _ := os.ReadFile(dest); string(got) != "second" {
		t.Errorf("installed %q, want the later file", got)
	}
	if left, _ := filepath.Glob(filepath.Join(dir, "x.glsl.*")); len(left) != 0 {
		t.Errorf("left %v", left)
	}
}

func TestABuildThatMovedDuringTheDownloadIsFetchedAgain(t *testing.T) {
	body := []byte("the newer build")
	sum := sha256.Sum256(body)
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) { w.Write(body) }))
	t.Cleanup(srv.Close)
	bin := t.TempDir()
	m := New(bin, slog.New(slog.DiscardHandler))
	m.running["tool"] = &Progress{Component: "tool"}
	asked := 0
	spec := component{name: "tool", files: []string{"tool.exe"}, resolve: func(context.Context, *Manager) (Release, error) {
		asked++
		if asked == 1 {
			return Release{Version: "1", URL: srv.URL + "/latest.exe", Digest: strings.Repeat("0", 64)}, nil
		}
		return Release{Version: "2", URL: srv.URL + "/latest.exe", Digest: hex.EncodeToString(sum[:])}, nil
	}}
	if err := m.install(t.Context(), &spec); err != nil {
		t.Fatal(err)
	}
	if raw, _ := os.ReadFile(filepath.Join(bin, "versions.json")); !strings.Contains(string(raw), `"tool": "2"`) {
		t.Errorf("recorded %s, want the build that was fetched", raw)
	}
	if p := m.Status()[0]; p.Version != "2" || p.Unchecked {
		t.Errorf("%+v", p)
	}

	spec.resolve = func(context.Context, *Manager) (Release, error) {
		return Release{Version: "3", URL: srv.URL + "/latest.exe", Digest: strings.Repeat("0", 64)}, nil
	}
	if err := m.install(t.Context(), &spec); err == nil || !strings.Contains(err.Error(), "checksum") {
		t.Errorf("the same wrong build twice: %v", err)
	}
	spec.resolve = func(context.Context, *Manager) (Release, error) {
		return Release{Version: "4", URL: srv.URL + "/latest.exe"}, nil
	}
	if err := m.install(t.Context(), &spec); err != nil || !m.Status()[0].Unchecked {
		t.Errorf("a build with no checksum: %v, %+v; want it installed and marked", err, m.Status()[0])
	}
}

func TestAnUnreadableVersionsFileIsKeptAside(t *testing.T) {
	dir := t.TempDir()
	m := New(dir, slog.New(slog.DiscardHandler))
	path := filepath.Join(dir, "versions.json")
	os.WriteFile(path, []byte(`{"ffmpeg": "9.0", "mpv"`), 0o644)
	if err := m.record("flyhigh", "1"); err != nil {
		t.Fatal(err)
	}
	if raw, _ := os.ReadFile(path); !strings.Contains(string(raw), `"flyhigh": "1"`) {
		t.Errorf("versions.json = %s", raw)
	}
	if raw, _ := os.ReadFile(path + ".bad"); !strings.Contains(string(raw), `"ffmpeg": "9.0"`) {
		t.Errorf("the unreadable file was not kept: %q", raw)
	}
	os.WriteFile(path, append([]byte("\xef\xbb\xbf"), []byte(`{"mpv": "2"}`)...), 0o644)
	if err := m.record("ffmpeg", "9.1"); err != nil {
		t.Fatal(err)
	}
	if raw, _ := os.ReadFile(path); !strings.Contains(string(raw), `"mpv": "2"`) || !strings.Contains(string(raw), `"ffmpeg": "9.1"`) {
		t.Errorf("a byte order mark lost the versions: %s", raw)
	}
}
