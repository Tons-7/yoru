package server

import (
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"yoru/internal/config"
	"yoru/internal/desktop"
	"yoru/internal/update"
)

func TestAppExitAndShow(t *testing.T) {
	exited, shown := make(chan struct{}), make(chan struct{})
	h := newHarness(t, config.Config{}, nil, func(d *Deps) {
		d.Exit = func() { close(exited) }
		d.ShowWindow = func() { close(shown) }
	})
	if rec := h.host(t, "POST", "/api/app/show", ""); rec.Code != http.StatusNoContent {
		t.Fatalf("show: %d %s", rec.Code, rec.Body)
	}
	if rec := h.host(t, "POST", "/api/app/exit", ""); rec.Code != http.StatusAccepted {
		t.Fatalf("exit: %d %s", rec.Code, rec.Body)
	}
	for name, ch := range map[string]chan struct{}{"show": shown, "exit": exited} {
		select {
		case <-ch:
		case <-time.After(2 * time.Second):
			t.Errorf("%s never reached its callback", name)
		}
	}
}

func TestTheAppBesideYoruIsNamed(t *testing.T) {
	yoru := filepath.Join(t.TempDir(), config.ExeName(config.Name))
	stays, asked := false, 0
	h := newHarness(t, config.Config{}, nil, func(d *Deps) {
		d.Desktop = desktop.Beside(yoru, d.Log)
		d.AppLeft = func() bool { asked++; return stays }
	})
	h.server.token = "s3cret"
	ask := func(method, path string) map[string]any {
		t.Helper()
		rec := h.host(t, method, path, "")
		var out map[string]any
		if err := json.Unmarshal(rec.Body.Bytes(), &out); err != nil || rec.Code != http.StatusOK {
			t.Fatalf("%s %s: %d %s", method, path, rec.Code, rec.Body)
		}
		return out
	}
	native := func() string { return fmt.Sprint(ask("GET", "/api/app")["native"]) }
	if got := native(); got != "map[here:false]" {
		t.Errorf("without an app: %s", got)
	}
	if err := os.WriteFile(config.DesktopExe(yoru), []byte("not a program"), 0o644); err != nil {
		t.Fatal(err)
	}
	if got := native(); got != "map[here:true]" {
		t.Errorf("with an app that doesn't start: %s", got)
	}
	if got := ask("GET", "/api/app")["version"]; got != update.Version {
		t.Errorf("Yoru's version is %v", got)
	}
	for _, stays = range []bool{true, false} {
		if got := ask("POST", "/api/app/closed")["stays"]; got != stays {
			t.Errorf("stays %v, want %v", got, stays)
		}
	}
	phone := newDevice(t, h)
	phone.get("/?token=s3cret", false)
	for path, method := range map[string]string{"/api/app": "GET", "/api/app/closed": "POST"} {
		if code := phone.do(method, path, "", false).StatusCode; code != http.StatusForbidden {
			t.Errorf("a phone asked %s: %d", path, code)
		}
	}
	if asked != 2 {
		t.Errorf("told %d times that the window closed, want 2", asked)
	}
}

func TestActivityListsOtherDevicesPlaying(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	h.server.token = "s3cret"
	seedShow(t, h, 7, 12)
	phone := newDevice(t, h)
	phone.get("/?token=s3cret", false)
	report := func(d *device, paused bool) {
		t.Helper()
		body := fmt.Sprintf(`{"animeId":7,"episode":3,"position":60,"duration":1400,"played":10,"paused":%v}`, paused)
		var code int
		if d == nil {
			code = h.host(t, "POST", "/api/progress", body).Code
		} else {
			code = d.do("POST", "/api/progress", body, false).StatusCode
		}
		if code != http.StatusOK {
			t.Fatalf("progress: HTTP %d", code)
		}
	}
	activity := func() []map[string]any {
		t.Helper()
		var out struct {
			Watching []map[string]any `json:"watching"`
		}
		json.Unmarshal(h.host(t, "GET", "/api/app/activity", "").Body.Bytes(), &out)
		return out.Watching
	}

	report(nil, false)
	if got := activity(); len(got) != 0 {
		t.Fatalf("the host's own playing counted: %v", got)
	}
	report(phone, false)
	got := activity()
	if len(got) != 1 || got[0]["device"] != "Chrome on Android" || got[0]["title"] == "" || got[0]["episode"] != float64(3) {
		t.Fatalf("activity = %v, want the phone on episode 3", got)
	}
	report(phone, true)
	if got := activity(); len(got) != 0 {
		t.Errorf("a paused phone still counts: %v", got)
	}

	tablet := newDevice(t, h)
	tablet.ua = "Mozilla/5.0 (Linux; Android 14; SM-X710) AppleWebKit/537.36 Firefox/128.0"
	tablet.get("/?token=s3cret", false)
	report(phone, false)
	report(tablet, false)
	if got := activity(); len(got) != 2 {
		t.Fatalf("activity = %v, want both devices at one address", got)
	}
	report(phone, true)
	if got := activity(); len(got) != 1 {
		t.Errorf("one device pausing took the other with it: %v", got)
	}
}

func TestActivityCountsTheFriendsInARoom(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	guests := func() any {
		t.Helper()
		var out map[string]any
		json.Unmarshal(h.host(t, "GET", "/api/app/activity", "").Body.Bytes(), &out)
		return out["guests"]
	}
	if got := guests(); got != float64(0) {
		t.Fatalf("without a room: %v guests", got)
	}
	room, _ := openRoom(t, h)
	if got := guests(); got != float64(0) {
		t.Errorf("alone in the room: %v guests, want 0", got)
	}
	left := &togetherMember{ID: "kim", Name: "Kim", Admitted: true}
	room.members = append(room.members, left, &togetherMember{ID: "alex", Name: "Alex", Admitted: true, Connected: true},
		&togetherMember{ID: "sam", Name: "Sam", Connected: true})
	if got := guests(); got != float64(1) {
		t.Errorf("with one friend in, one gone and one still asking: %v guests, want 1", got)
	}
	room.ended = true
	if got := guests(); got != float64(0) {
		t.Errorf("after the room ended: %v guests", got)
	}
}

func TestLeavingNamesWhoStillWatches(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	seedShow(t, h, 7, 12)
	if got := h.server.ExitStops(t.Context()); len(got) != 0 {
		t.Fatalf("nobody watches, yet %q", got)
	}
	phone := httptest.NewRequest("POST", "/api/progress", nil)
	phone.RemoteAddr = "192.168.1.50:5555"
	phone.Header.Set("User-Agent", "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Mobile Safari/537.36")
	h.server.noteWatching(phone, 7, 3, false)
	room, _ := openRoom(t, h)
	room.members = append(room.members, &togetherMember{ID: "alex", Name: "Alex", Admitted: true, Connected: true})
	want := []string{
		"Chrome on Android is watching " + h.store.ShownTitle(t.Context(), 7) + ", episode 3",
		"Your watch-together room, with 1 friend in it",
	}
	if got := h.server.ExitStops(t.Context()); !slices.Equal(got, want) {
		t.Errorf("leaving stops %q, want %q", got, want)
	}
}

func TestTheStartMenuSwitch(t *testing.T) {
	h := newHarness(t, config.Config{}, nil)
	in, has, is, other, set := false, hasStartMenu, inStartMenu, otherInStartMenu, setInStartMenu
	t.Cleanup(func() { hasStartMenu, inStartMenu, otherInStartMenu, setInStartMenu = has, is, other, set })
	hasStartMenu = true
	inStartMenu = func(string) bool { return in }
	otherInStartMenu = func(string) string { return "" }
	setInStartMenu = func(_ string, on bool) error { in = on; return nil }
	shows := func(method, path, body string) bool {
		t.Helper()
		rec := h.host(t, method, path, body)
		var out struct {
			StartMenu struct{ On bool }
		}
		if err := json.Unmarshal(rec.Body.Bytes(), &out); err != nil || rec.Code != http.StatusOK {
			t.Fatalf("%s %s: %d %s", method, path, rec.Code, rec.Body)
		}
		return out.StartMenu.On
	}
	if shows("GET", "/api/app/startup", "") {
		t.Error("on before it was turned on")
	}
	if !shows("POST", "/api/app/start-menu", `{"on":true}`) || !in {
		t.Error("turning it on added nothing")
	}
	if shows("POST", "/api/app/start-menu", `{"on":false}`) || in {
		t.Error("turning it off removed nothing")
	}
	hasStartMenu = false
	if rec := h.host(t, "GET", "/api/app/startup", ""); strings.Contains(rec.Body.String(), "startMenu") {
		t.Errorf("a computer without a Start menu offers one: %s", rec.Body)
	}
}

func TestLogIsTheLastRunAndThisOne(t *testing.T) {
	dir := t.TempDir()
	os.WriteFile(filepath.Join(dir, "yoru.log.1"), []byte("msg=before\n"), 0o644)
	os.WriteFile(filepath.Join(dir, "yoru.log"), []byte("msg=now"), 0o644)
	h := newHarness(t, config.Config{}.WithDataDir(dir), nil)

	rec := h.host(t, "GET", "/api/log", "")
	body := rec.Body.String()
	if rec.Code != http.StatusOK || !strings.Contains(body, "Previous run") || !strings.Contains(body, "This run") ||
		strings.Index(body, "msg=before") > strings.Index(body, "msg=now") || !strings.HasSuffix(body, "msg=now\n") {
		t.Fatalf("log: %d %q", rec.Code, body)
	}
	if rec.Header().Get("Content-Disposition") != "" {
		t.Error("a copy was sent as a download")
	}
	rec = h.host(t, "GET", "/api/log?download=1", "")
	if d := rec.Header().Get("Content-Disposition"); !strings.Contains(d, "attachment") || !strings.Contains(d, ".txt") {
		t.Errorf("a save got %q", d)
	}
}
