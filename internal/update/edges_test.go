package update

import (
	"archive/zip"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"runtime"
	"strconv"
	"strings"
	"testing"
	"time"

	"yoru/internal/config"
)

func TestRollbackNeedsThePreviousVersion(t *testing.T) {
	exe := filepath.Join(t.TempDir(), config.ExeName("yoru"))
	os.WriteFile(exe, []byte("the only one"), 0o755)
	if HasPrevious(exe) {
		t.Error("a previous version is claimed where there is none")
	}
	if err := Rollback(exe); err == nil {
		t.Fatal("rolled back to nothing")
	}
	if b, _ := os.ReadFile(exe); string(b) != "the only one" {
		t.Fatalf("the program is now %q", b)
	}

	os.WriteFile(exe+".old", []byte("previous"), 0o755)
	if !HasPrevious(exe) {
		t.Error("the previous version is not seen")
	}
	if runtime.GOOS == "windows" {
		held, err := os.Open(exe + ".old")
		if err != nil {
			t.Fatal(err)
		}
		if err := Rollback(exe); err == nil {
			t.Error("a held file was moved")
		}
		held.Close()
		if b, _ := os.ReadFile(exe); string(b) != "the only one" {
			t.Fatalf("after a failed rollback the program is %q, want it put back", b)
		}
	}

	os.Remove(exe)
	if err := Rollback(exe); err != nil {
		t.Fatalf("with the failed program already gone: %v", err)
	}
	if b, _ := os.ReadFile(exe); string(b) != "previous" {
		t.Fatalf("the program is %q, want the previous one", b)
	}
}

func TestWaitForGivesUpOnNonsenseAndOnTime(t *testing.T) {
	quick := func(name string, args ...string) {
		t.Helper()
		at := time.Now()
		WaitFor(args, 10*time.Second)
		if took := time.Since(at); took > 5*time.Second {
			t.Errorf("%s: waited %s", name, took)
		}
	}
	quick("nothing to wait for", "--no-window")
	quick("no number", "--wait-for")
	quick("not a number", "--wait-for", "yoru")
	quick("a number no process has", "--wait-for", "0")
	quick("below zero", "--wait-for", "-4")
	quick("a process long gone", "--wait-for", "2147480000")

	at := time.Now()
	WaitFor([]string{"--wait-for", strconv.Itoa(os.Getpid())}, 500*time.Millisecond)
	if took := time.Since(at); took < 500*time.Millisecond || took > 5*time.Second {
		t.Errorf("waited %s for a process that never ends, want the limit", took)
	}
}

func TestANewerReleaseReplacesTheOneWaiting(t *testing.T) {
	setVersion(t, "2026.08.24")
	first := fakeGitHub(t, "2026.08.27", []byte("27"), true)
	exe := filepath.Join(t.TempDir(), config.ExeName("yoru"))
	os.WriteFile(exe, []byte("old"), 0o755)
	u := newUpdater(t, testStore(t), first, exe)
	u.launch = func(string) error { return nil }
	ready := func(version string) {
		t.Helper()
		if err := u.Prepare(); err != nil {
			t.Fatal(err)
		}
		for end := time.Now().Add(10 * time.Second); u.Status().Stage != StageReady; time.Sleep(20 * time.Millisecond) {
			if s := u.Status(); s.Stage == StageFailed || time.Now().After(end) {
				t.Fatalf("%s never ready: %+v", version, s)
			}
		}
		if got := u.Status().Staged; got != version {
			t.Fatalf("staged %s, want %s", got, version)
		}
	}
	if _, err := u.Check(t.Context()); err != nil {
		t.Fatal(err)
	}
	ready("2026.08.27")

	second := fakeGitHub(t, "2026.08.30", []byte("30"), true)
	u.api, u.web = second.URL, second.URL
	st, err := u.Check(t.Context())
	if err != nil || st.Stage != StageIdle || st.Staged != "" || !st.Available {
		t.Fatalf("after a newer release: %+v, %v; want the old download dropped", st, err)
	}
	if err := u.Install(); err == nil {
		t.Fatal("the older download was installed")
	}
	if b, _ := os.ReadFile(exe); string(b) != "old" {
		t.Fatalf("the program is %q", b)
	}
	ready("2026.08.30")
	if err := u.Install(); err != nil {
		t.Fatal(err)
	}
	if b, _ := os.ReadFile(exe); string(b) != "30" {
		t.Fatalf("installed %q", b)
	}
}

func TestReadingTheSiteWhenTheReleaseLacksThisSystem(t *testing.T) {
	setVersion(t, "2026.08.24")
	status := http.StatusNotFound
	var site *httptest.Server
	site = httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if strings.HasSuffix(r.URL.Path, "/releases/latest") {
			http.Redirect(w, r, site.URL+"/"+Repo+"/releases/tag/v2026.08.27", http.StatusFound)
			return
		}
		w.WriteHeader(status)
	}))
	defer site.Close()
	u := newUpdater(t, testStore(t), site, filepath.Join(t.TempDir(), "yoru.exe"))
	rel, err := u.latestFromSite(t.Context())
	if err != nil || rel.URL != "" || rel.Version != "2026.08.27" {
		t.Errorf("a release without this system's file: %+v, %v", rel, err)
	}
	status = http.StatusBadGateway
	if rel, err := u.latestFromSite(t.Context()); err == nil || !strings.Contains(err.Error(), "502") {
		t.Errorf("the site failing: %+v, %v", rel, err)
	}

	empty := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) { w.Write([]byte("no releases")) }))
	defer empty.Close()
	u.web = empty.URL
	if _, err := u.latestFromSite(t.Context()); err == nil {
		t.Error("a page that names no release gave one")
	}
}

func TestWhatCountsAsARateLimit(t *testing.T) {
	answer := func(status int, header map[string]string) *http.Response {
		res := &http.Response{StatusCode: status, Header: http.Header{}}
		for k, v := range header {
			res.Header.Set(k, v)
		}
		return res
	}
	for name, res := range map[string]*http.Response{
		"fine":                  answer(200, nil),
		"refused, no limit":     answer(403, nil),
		"refused, limit left":   answer(403, map[string]string{"X-RateLimit-Remaining": "12"}),
		"failing, zero left":    answer(500, map[string]string{"X-RateLimit-Remaining": "0"}),
		"too many, no headers":  answer(429, nil),
		"retry after a date":    answer(403, map[string]string{"Retry-After": "Wed, 21 Oct 2026 07:28:00 GMT"}),
		"refused, odd leftover": answer(403, map[string]string{"X-RateLimit-Remaining": "none"}),
	} {
		if err := limitOf(res); err != nil {
			t.Errorf("%s: %v", name, err)
		}
	}
	for name, res := range map[string]*http.Response{
		"retry after": answer(429, map[string]string{"Retry-After": "600"}),
		"none left":   answer(403, map[string]string{"X-RateLimit-Remaining": "0", "X-RateLimit-Reset": strconv.FormatInt(time.Now().Add(10*time.Minute).Unix(), 10)}),
	} {
		if err := limitOf(res); err == nil || !strings.Contains(err.Error(), "10 min") {
			t.Errorf("%s: %v, want about 10 min", name, err)
		}
	}
	if err := limitOf(answer(403, map[string]string{"X-RateLimit-Remaining": "0"})); err == nil || !strings.Contains(err.Error(), "for now") {
		t.Errorf("no reset time: %v", err)
	}

	refused := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) { w.WriteHeader(http.StatusForbidden) }))
	defer refused.Close()
	u := newUpdater(t, testStore(t), refused, filepath.Join(t.TempDir(), "yoru.exe"))
	if _, err := u.latest(t.Context()); err == nil || !strings.Contains(err.Error(), "HTTP 403") {
		t.Errorf("a plain refusal: %v", err)
	}
}

func TestTheProgramIsFoundInsideTheArchive(t *testing.T) {
	want := config.ExeName(config.Name)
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
		dest := exe + ".new"
		_, err := unpack(archive, exe)
		if (err == nil) != c.ok {
			t.Errorf("%s: %v", name, err)
		}
		if b, _ := os.ReadFile(dest); c.ok && string(b) != "program" || !c.ok && b != nil {
			t.Errorf("%s: wrote %q", name, b)
		}
	}
	if _, err := unpack(filepath.Join(t.TempDir(), "none.zip"), filepath.Join(t.TempDir(), "x")); err == nil {
		t.Error("a missing archive unpacked")
	}
}
