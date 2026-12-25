package deps

import (
	"archive/zip"
	"context"
	"crypto/rand"
	"errors"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
	"time"

	"yoru/internal/fetch"
)

func TestInstallReplacesWholeOrNotAtAll(t *testing.T) {
	dir := t.TempDir()
	dest := filepath.Join(dir, "ffmpeg.exe")
	if err := os.WriteFile(dest, []byte("old"), 0o755); err != nil {
		t.Fatal(err)
	}

	src := filepath.Join(dir, "download")
	if err := os.WriteFile(src, []byte("new"), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := install(src, dest); err != nil {
		t.Fatalf("replacing the binary: %v", err)
	}
	if got, _ := os.ReadFile(dest); string(got) != "new" {
		t.Fatalf("dest = %q, want the new binary", got)
	}

	if err := install(filepath.Join(dir, "missing"), dest); err == nil {
		t.Fatal("a failed copy reported success")
	}
	if got, _ := os.ReadFile(dest); string(got) != "new" {
		t.Fatalf("a failed install damaged the binary: %q", got)
	}
	if _, err := os.Stat(dest + ".new"); err == nil {
		t.Error("the failed copy was left behind")
	}
}

func TestKnownComponents(t *testing.T) {
	for _, name := range []string{"ffmpeg", "mpv", "anime4k", "flyhigh", "cloudflared"} {
		if !Known(name) {
			t.Errorf("%s should be installable", name)
		}
	}
	if Known("rqbit") || Known("definitely-not-a-component") {
		t.Error("an unknown name must not be installable")
	}
}

func TestSha256OfIgnoresOtherAlgorithms(t *testing.T) {
	if got := sha256Of("sha256:ab12"); got != "ab12" {
		t.Errorf("sha256 digest = %q", got)
	}
	for _, d := range []string{"sha512:ab12", "ab12", ""} {
		if got := sha256Of(d); got != "" {
			t.Errorf("sha256Of(%q) = %q, want empty", d, got)
		}
	}
}

func writeZip(t *testing.T, path string, entries map[string]string) {
	t.Helper()

	f, err := os.Create(path)
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()

	w := zip.NewWriter(f)
	for name, body := range entries {
		e, err := w.Create(name)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := e.Write([]byte(body)); err != nil {
			t.Fatal(err)
		}
	}
	if err := w.Close(); err != nil {
		t.Fatal(err)
	}
}

func TestUnzipWritesNestedEntries(t *testing.T) {
	dir := t.TempDir()
	archive := filepath.Join(dir, "a.zip")
	writeZip(t, archive, map[string]string{
		"shaders/one.glsl": "one",
		"two.glsl":         "two",
	})

	dest := filepath.Join(dir, "out")
	if err := unzip(archive, dest, nil); err != nil {
		t.Fatal(err)
	}

	for name, want := range map[string]string{
		filepath.Join(dest, "shaders", "one.glsl"): "one",
		filepath.Join(dest, "two.glsl"):            "two",
	} {
		got, err := os.ReadFile(name)
		if err != nil {
			t.Fatalf("%s: %v", name, err)
		}
		if string(got) != want {
			t.Errorf("%s = %q, want %q", name, got, want)
		}
	}
}

func TestUn7zReadsLZMAWithoutTar(t *testing.T) {
	if runtime.GOOS != "windows" {
		t.Skip("bsdtar writes the 7z fixture")
	}
	dir := t.TempDir()
	src := filepath.Join(dir, "src")
	if err := os.MkdirAll(filepath.Join(src, "mpv-x86_64", "doc"), 0o755); err != nil {
		t.Fatal(err)
	}
	os.WriteFile(filepath.Join(src, "mpv-x86_64", "mpv.exe"), []byte("MZ mpv"), 0o755)
	os.WriteFile(filepath.Join(src, "mpv-x86_64", "doc", "manual.txt"), []byte("manual"), 0o644)

	cmd := exec.Command(filepath.Join(os.Getenv("SystemRoot"), "System32", "tar.exe"), "--format", "7zip", "--options", "7zip:compression=lzma1", "-cf", "mpv.7z", "-C", "src", "mpv-x86_64")
	cmd.Dir = dir
	if out, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("fixture: %v: %s", err, out)
	}

	dest := filepath.Join(dir, "out")
	if err := extract(context.Background(), filepath.Join(dir, "mpv.7z"), dest, nil); err != nil {
		t.Fatal(err)
	}
	for name, want := range map[string]string{
		filepath.Join(dest, "mpv-x86_64", "mpv.exe"):           "MZ mpv",
		filepath.Join(dest, "mpv-x86_64", "doc", "manual.txt"): "manual",
	} {
		got, err := os.ReadFile(name)
		if err != nil {
			t.Fatal(err)
		}
		if string(got) != want {
			t.Errorf("%s = %q, want %q", name, got, want)
		}
	}
}

func TestUnzipRefusesToEscapeTheTarget(t *testing.T) {
	dir := t.TempDir()
	archive := filepath.Join(dir, "evil.zip")
	writeZip(t, archive, map[string]string{"../escaped.txt": "nope"})

	if err := unzip(archive, filepath.Join(dir, "out"), nil); err == nil {
		t.Fatal("expected an error for an entry outside the target")
	}
	if _, err := os.Stat(filepath.Join(dir, "escaped.txt")); err == nil {
		t.Error("the entry was written outside the target directory")
	}
}

func TestFindAllMatchesByPattern(t *testing.T) {
	dir := t.TempDir()
	if err := os.MkdirAll(filepath.Join(dir, "nested"), 0o755); err != nil {
		t.Fatal(err)
	}
	for _, name := range []string{"a.glsl", filepath.Join("nested", "b.glsl"), "c.txt"} {
		if err := os.WriteFile(filepath.Join(dir, name), []byte("x"), 0o644); err != nil {
			t.Fatal(err)
		}
	}

	found, err := findAll(dir, "*.glsl")
	if err != nil {
		t.Fatal(err)
	}
	if len(found) != 2 {
		t.Errorf("found %d, want 2: %v", len(found), found)
	}
}

func TestRecordKeepsOtherVersions(t *testing.T) {
	dir := t.TempDir()
	m := New(dir, nil)

	if err := m.record("ffmpeg", "9.0"); err != nil {
		t.Fatal(err)
	}
	if err := m.record("mpv", "20260814"); err != nil {
		t.Fatal(err)
	}

	if got := m.LatestKnown("ffmpeg"); got != "9.0" {
		t.Errorf("newest ffmpeg known = %q, want the one just installed", got)
	}

	raw, err := os.ReadFile(filepath.Join(dir, "versions.json"))
	if err != nil {
		t.Fatal(err)
	}
	for _, want := range []string{`"ffmpeg": "9.0"`, `"mpv": "20260814"`} {
		if !strings.Contains(string(raw), want) {
			t.Errorf("versions.json missing %s:\n%s", want, raw)
		}
	}
}

func TestRemoveObsolete(t *testing.T) {
	dir := t.TempDir()
	m := New(dir, nil)
	os.WriteFile(filepath.Join(dir, "rqbit.exe"), []byte("x"), 0o755)
	os.WriteFile(filepath.Join(dir, "ffmpeg.exe"), []byte("x"), 0o755)
	m.record("rqbit", "9.0.1")
	m.record("ffmpeg", "9.0")

	removed := m.RemoveObsolete()
	if len(removed) != 1 || removed[0] != "rqbit.exe" {
		t.Fatalf("removed %v", removed)
	}
	if _, err := os.Stat(filepath.Join(dir, "ffmpeg.exe")); err != nil {
		t.Error("ffmpeg was removed")
	}
	raw, _ := os.ReadFile(filepath.Join(dir, "versions.json"))
	if strings.Contains(string(raw), "rqbit") || !strings.Contains(string(raw), "ffmpeg") {
		t.Errorf("versions.json = %s", raw)
	}
}

func TestRemoveObsoleteSweepsInterruptedInstalls(t *testing.T) {
	dir := t.TempDir()
	m := New(dir, nil)
	os.MkdirAll(filepath.Join(dir, ".install-123", "ffmpeg"), 0o755)
	stale := time.Now().Add(-2 * installInFlight)
	os.Chtimes(filepath.Join(dir, ".install-123"), stale, stale)
	os.MkdirAll(filepath.Join(dir, ".install-456", "ffmpeg"), 0o755)
	os.WriteFile(filepath.Join(dir, "mpv.exe.new"), []byte("x"), 0o644)
	os.WriteFile(filepath.Join(dir, "ffmpeg.exe"), []byte("x"), 0o755)
	os.MkdirAll(filepath.Join(dir, "shaders"), 0o755)
	os.WriteFile(filepath.Join(dir, "shaders", "Anime4K_Clamp.glsl.old"), []byte("x"), 0o644)
	os.WriteFile(filepath.Join(dir, "backup.old"), []byte("x"), 0o644)
	os.MkdirAll(filepath.Join(dir, "notes.new"), 0o755)
	os.WriteFile(filepath.Join(dir, "rqbit.exe"), []byte("x"), 0o755)
	os.WriteFile(filepath.Join(dir, "yoru.exe.old"), []byte("x"), 0o755)

	m.RemoveObsolete()
	for _, gone := range []string{".install-123", "mpv.exe.new", filepath.Join("shaders", "Anime4K_Clamp.glsl.old")} {
		if _, err := os.Stat(filepath.Join(dir, gone)); err == nil {
			t.Errorf("%s was left behind", gone)
		}
	}
	for _, kept := range []string{".install-456", "ffmpeg.exe", "shaders", "backup.old", "notes.new", "rqbit.exe", "yoru.exe.old"} {
		if _, err := os.Stat(filepath.Join(dir, kept)); err != nil {
			t.Errorf("%s was removed", kept)
		}
	}
}

func TestDownloadEndsOnlyOnSilence(t *testing.T) {
	old := stallAfter
	stallAfter = 600 * time.Millisecond
	t.Cleanup(func() { stallAfter = old })

	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		for i := range 6 {
			w.Write([]byte("chunk"))
			w.(http.Flusher).Flush()
			if r.URL.Path == "/silent" && i == 1 {
				<-r.Context().Done()
				return
			}
			time.Sleep(80 * time.Millisecond)
		}
	}))
	t.Cleanup(srv.Close)

	m := New(t.TempDir(), slog.New(slog.NewTextHandler(io.Discard, nil)))
	m.http.Timeout = 200 * time.Millisecond
	dest := filepath.Join(t.TempDir(), "file")
	if err := m.download(context.Background(), "ffmpeg", srv.URL+"/slow", dest, ""); err != nil {
		t.Fatalf("a slow but steady download failed: %v", err)
	}
	if err := m.download(context.Background(), "ffmpeg", srv.URL+"/silent", dest, ""); !errors.Is(err, fetch.ErrStalled) {
		t.Fatalf("a silent download: %v, want the stall named", err)
	}
}

func TestALookupThatNeverAnswersCanBeTriedAgain(t *testing.T) {
	if lookupTimeout > 2*time.Minute {
		t.Errorf("a lookup may take %v", lookupTimeout)
	}
	old := lookupTimeout
	lookupTimeout = 100 * time.Millisecond
	t.Cleanup(func() { lookupTimeout = old })
	srv := httptest.NewServer(http.HandlerFunc(func(_ http.ResponseWriter, r *http.Request) { <-r.Context().Done() }))
	t.Cleanup(srv.Close)

	m := New(t.TempDir(), slog.New(slog.NewTextHandler(io.Discard, nil)))
	m.github = srv.URL
	if err := m.Install("anime4k"); err != nil {
		t.Fatal(err)
	}
	for deadline := time.Now().Add(10 * time.Second); ; time.Sleep(10 * time.Millisecond) {
		if st := m.Status(); len(st) == 1 && st[0].Stage == StageFailed {
			break
		}
		if time.Now().After(deadline) {
			t.Fatalf("still %+v", m.Status())
		}
	}
}

func TestASmallDownloadShowsItsProgress(t *testing.T) {
	const size = 3700 << 10
	var seen []int64
	c := &counter{reader: io.LimitReader(rand.Reader, size), report: func(n int64) { seen = append(seen, n) }}
	if _, err := io.CopyBuffer(struct{ io.Writer }{io.Discard}, c, make([]byte, 32<<10)); err != nil {
		t.Fatal(err)
	}
	if len(seen) < 10 || seen[0] > 512<<10 || seen[len(seen)-1] != size {
		t.Errorf("shown at %v", seen)
	}
}

func TestComponentKeepsOnlyItsFiles(t *testing.T) {
	ffmpeg := component{files: []string{"ffmpeg.exe", "ffprobe.exe"}}
	shaders := component{glob: "*.glsl"}
	for _, c := range []struct {
		c    *component
		name string
		want bool
	}{
		{&ffmpeg, "ffmpeg-7.1/bin/ffmpeg.exe", true},
		{&ffmpeg, `ffmpeg-7.1\bin\ffprobe.exe`, true},
		{&ffmpeg, "ffmpeg-7.1/doc/ffmpeg.html", false},
		{&ffmpeg, "ffmpeg-7.1/bin/ffplay.exe", false},
		{&shaders, "glsl/Upscale/Anime4K_Upscale_CNN_x2_M.glsl", true},
		{&shaders, "README.md", false},
	} {
		if got := c.c.wants(c.name); got != c.want {
			t.Errorf("wants(%q) = %v, want %v", c.name, got, c.want)
		}
	}
}
