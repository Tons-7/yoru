package server

import (
	"bytes"
	"cmp"
	"context"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"os"
	"path/filepath"
	"slices"
	"sync"
	"time"

	"yoru/internal/config"
	"yoru/internal/shortcut"
	"yoru/internal/tray"
	"yoru/internal/update"
)

var openLink = config.OpenLink

func (s *Server) openOutside(w http.ResponseWriter, r *http.Request) {
	var body struct {
		URL string `json:"url"`
	}
	if !decode(w, r, &body) {
		return
	}
	u, err := url.Parse(body.URL)
	if err != nil || (u.Scheme != "https" && u.Scheme != "http") || u.Host == "" {
		send(w, http.StatusBadRequest, map[string]any{"error": "only web addresses open in the browser"})
		return
	}
	if err := openLink(u.String()); err != nil {
		s.fail(w, "open a link in the browser", err)
		return
	}
	w.WriteHeader(http.StatusNoContent)
}

func (s *Server) appExit(w http.ResponseWriter, r *http.Request) {
	if s.exit == nil {
		send(w, http.StatusServiceUnavailable, map[string]any{"error": "this Yoru can't be exited from here"})
		return
	}
	send(w, http.StatusAccepted, map[string]any{"exiting": true})
	go func() {
		time.Sleep(200 * time.Millisecond)
		s.exit()
	}()
}

func (s *Server) appStartup(w http.ResponseWriter, r *http.Request) {
	exe, err := os.Executable()
	if err != nil {
		s.fail(w, "find Yoru's program", err)
		return
	}
	if r.Method == http.MethodPost {
		var body struct {
			On bool `json:"on"`
		}
		if !decode(w, r, &body) {
			return
		}
		if err := shortcut.SetAtSignIn(exe, body.On); err != nil {
			s.fail(w, "start at sign-in", err)
			return
		}
	}
	s.sendStartup(w, exe)
}

func (s *Server) sendStartup(w http.ResponseWriter, exe string) {
	on, err := shortcut.AtSignIn(exe)
	if err != nil {
		s.fail(w, "start at sign-in", err)
		return
	}
	out := map[string]any{"on": on, "tray": tray.Available, "awakeProblem": s.awakeProblem(), "other": shortcut.OtherAtSignIn(exe)}
	if hasStartMenu {
		out["startMenu"] = map[string]any{"on": inStartMenu(exe), "other": otherInStartMenu(exe)}
	}
	send(w, http.StatusOK, out)
}

var (
	hasStartMenu     = shortcut.HasStartMenu
	inStartMenu      = shortcut.InStartMenu
	otherInStartMenu = shortcut.OtherInStartMenu
	setInStartMenu   = shortcut.SetInStartMenu
)

func (s *Server) appStartMenu(w http.ResponseWriter, r *http.Request) {
	var body struct {
		On bool `json:"on"`
	}
	if !decode(w, r, &body) {
		return
	}
	if !hasStartMenu {
		send(w, http.StatusConflict, map[string]any{"error": "This computer has no Start menu."})
		return
	}
	exe, err := os.Executable()
	if err != nil {
		s.fail(w, "find Yoru's program", err)
		return
	}
	if err := setInStartMenu(exe, body.On); err != nil {
		s.fail(w, "change the Start menu", err)
		return
	}
	s.sendStartup(w, exe)
}

type watching struct {
	device           string
	animeID, episode int
	at               time.Time
}

const watchingFor = 45 * time.Second

func (s *Server) noteWatching(r *http.Request, animeID, episode int, stopped bool) {
	key := watcherKey(r)
	s.watchingMu.Lock()
	defer s.watchingMu.Unlock()
	if stopped {
		delete(s.watching, key)
		return
	}
	if s.watching == nil {
		s.watching = map[string]watching{}
	}
	s.watching[key] = watching{device: deviceName(r.UserAgent()), animeID: animeID, episode: episode, at: time.Now()}
}

func watcherKey(r *http.Request) string {
	if id := requestDevice(r); id != "" {
		return "device " + id
	}
	return clientAddr(r) + " " + r.UserAgent()
}

type playingOn struct {
	Device  string `json:"device"`
	Title   string `json:"title"`
	Episode int    `json:"episode"`
}

func (s *Server) appActivity(w http.ResponseWriter, r *http.Request) {
	send(w, http.StatusOK, map[string]any{"watching": s.playingElsewhere(r.Context()), "guests": s.roomGuests()})
}

func (s *Server) ExitStops(ctx context.Context) []string {
	var out []string
	for _, p := range s.playingElsewhere(ctx) {
		line := p.Device + " is watching " + cmp.Or(p.Title, "an episode")
		if p.Episode > 0 {
			line += fmt.Sprintf(", episode %d", p.Episode)
		}
		out = append(out, line)
	}
	if guests := s.roomGuests(); guests == 1 {
		out = append(out, "Your watch-together room, with 1 friend in it")
	} else if guests > 1 {
		out = append(out, fmt.Sprintf("Your watch-together room, with %d friends in it", guests))
	}
	return out
}

func (s *Server) playingElsewhere(ctx context.Context) []playingOn {
	s.watchingMu.Lock()
	var now []watching
	for addr, v := range s.watching {
		if time.Since(v.at) > watchingFor {
			delete(s.watching, addr)
			continue
		}
		now = append(now, v)
	}
	s.watchingMu.Unlock()
	out := []playingOn{}
	for _, v := range now {
		out = append(out, playingOn{Device: v.device, Title: s.store.ShownTitle(ctx, v.animeID), Episode: v.episode})
	}
	slices.SortFunc(out, func(a, b playingOn) int { return cmp.Compare(a.Device, b.Device) })
	if len(out) == 0 && s.linkInUse() {
		out = append(out, playingOn{Device: "Another app or TV"})
	}
	if s.playback != nil && s.playback.PlayerOpen() {
		animeID, episode, _ := s.playback.External()
		out = append(out, playingOn{Device: "The video player on this PC", Title: s.store.ShownTitle(ctx, animeID), Episode: episode})
	}
	return out
}

func (s *Server) appShow(w http.ResponseWriter, r *http.Request) {
	if s.showWindow == nil {
		send(w, http.StatusServiceUnavailable, map[string]any{"error": "this Yoru has no window"})
		return
	}
	go s.showWindow()
	w.WriteHeader(http.StatusNoContent)
}

func (s *Server) appPair(w http.ResponseWriter, r *http.Request) {
	native := map[string]any{"here": s.desktop.Here()}
	if version := s.desktop.Version(); version != "" {
		native["version"] = version
	}
	send(w, http.StatusOK, map[string]any{"version": update.Version, "native": native})
}

func (s *Server) appClosed(w http.ResponseWriter, r *http.Request) {
	if s.appLeft == nil {
		send(w, http.StatusOK, map[string]any{"stays": true})
		return
	}
	send(w, http.StatusOK, map[string]any{"stays": s.appLeft()})
}

func (s *Server) logText(w http.ResponseWriter, r *http.Request) {
	var b bytes.Buffer
	for _, part := range []struct{ label, name string }{
		{"Previous run", config.Name + ".log.1"}, {"This run", config.Name + ".log"},
	} {
		data, err := readCapped(filepath.Join(s.cfg.DataDir(), part.name), 8<<20)
		if err != nil {
			continue
		}
		fmt.Fprintf(&b, "==== %s (%s) ====\n", part.label, part.name)
		b.Write(data)
		if len(data) > 0 && data[len(data)-1] != '\n' {
			b.WriteByte('\n')
		}
	}
	w.Header().Set("Content-Type", "text/plain; charset=utf-8")
	w.Header().Set("Cache-Control", "no-store")
	if r.URL.Query().Has("download") {
		w.Header().Set("Content-Disposition",
			fmt.Sprintf(`attachment; filename="yoru-log-%s.txt"`, time.Now().Format("2006-01-02-1504")))
	}
	w.Write(b.Bytes())
}

func readCapped(path string, max int64) ([]byte, error) {
	f, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	if st, err := f.Stat(); err == nil && st.Size() > max {
		f.Seek(st.Size()-max, io.SeekStart)
	}
	return io.ReadAll(io.LimitReader(f, max))
}

func (s *Server) logFolder(w http.ResponseWriter, r *http.Request) {
	if err := config.Reveal(filepath.Join(s.cfg.DataDir(), config.Name+".log")); err != nil {
		s.fail(w, "show the log", err)
		return
	}
	w.WriteHeader(http.StatusNoContent)
}

var clientErrors = struct {
	sync.Mutex
	seen map[string]time.Time
}{seen: map[string]time.Time{}}

func (s *Server) clientError(w http.ResponseWriter, r *http.Request) {
	var body struct {
		Message        string `json:"message"`
		Stack          string `json:"stack"`
		ComponentStack string `json:"componentStack"`
		Path           string `json:"path"`
	}
	if !decode(w, r, &body) {
		return
	}
	message := clip(body.Message, 300)
	now := time.Now()
	clientErrors.Lock()
	last, seen := clientErrors.seen[message]
	quiet := seen && now.Sub(last) < 10*time.Minute
	if !quiet {
		if len(clientErrors.seen) > 200 {
			clear(clientErrors.seen)
		}
		clientErrors.seen[message] = now
	}
	clientErrors.Unlock()
	if !quiet {
		s.log.Warn("page crashed", "message", message, "path", clip(body.Path, 200), "device", deviceName(r.UserAgent()),
			"stack", clip(body.Stack, 2000), "components", clip(body.ComponentStack, 2000))
	}
	w.WriteHeader(http.StatusNoContent)
}

func clip(s string, n int) string {
	if len(s) <= n {
		return s
	}
	return s[:n]
}
