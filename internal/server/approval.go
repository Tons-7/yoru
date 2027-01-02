package server

import (
	"cmp"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"html"
	"net/http"
	"strings"
	"sync"
	"time"

	"yoru/internal/store"
)

const (
	approvalSetting = "access.approval"
	deviceCookie    = "yoru_device"

	approvalOff    = "off"
	approvalOnce   = "once"
	approvalAlways = "always"

	approvalIdle = 30 * time.Minute
	maxPending   = 20
)

type approvals struct {
	asking sync.Mutex
	mu     sync.Mutex
	loaded bool
	mode   string
	status map[string]string
	seen   map[string]time.Time
	used   map[string]time.Time
}

func (s *Server) loadApprovals(ctx context.Context) {
	a := &s.approvals
	if a.loaded {
		return
	}
	a.mode, a.status, a.seen, a.used = approvalOff, map[string]string{}, map[string]time.Time{}, map[string]time.Time{}
	if s.store == nil {
		a.loaded = true
		return
	}
	if mode, _ := s.store.Setting(ctx, approvalSetting); mode == approvalOnce || mode == approvalAlways {
		a.mode = mode
	}
	devices, err := s.store.Devices(ctx)
	if err != nil {
		s.log.Warn("load devices", "err", err)
		a.mode = approvalOnce
		return
	}
	for _, d := range devices {
		a.status[d.ID] = d.Status
	}
	a.loaded = true
}

func deviceID(secret string) string {
	sum := sha256.Sum256([]byte(secret))
	return hex.EncodeToString(sum[:16])
}

func requestDevice(r *http.Request) string {
	if c, err := r.Cookie(deviceCookie); err == nil && c.Value != "" {
		return deviceID(c.Value)
	}
	return ""
}

func (s *Server) admit(w http.ResponseWriter, r *http.Request) bool {
	a := &s.approvals
	a.mu.Lock()
	s.loadApprovals(r.Context())
	if a.mode == approvalOff {
		a.mu.Unlock()
		return true
	}

	id := requestDevice(r)
	status, now := a.status[id], time.Now()
	if status == store.DeviceApproved {
		if a.mode == approvalOnce || now.Sub(a.seen[id]) <= approvalIdle {
			a.seen[id], a.used[id] = now, now
			a.mu.Unlock()
			return true
		}
		status = ""
	}

	navigation := r.Method == http.MethodGet && strings.Contains(r.Header.Get("Accept"), "text/html")
	name := deviceName(r.UserAgent())
	a.mu.Unlock()
	if status == "" && (id != "" || navigation) {
		status = s.requestAccess(w, r, id, name)
	} else if status == "" && r.URL.Path == "/api/access/me" && s.asksAlongside(r, name) {
		status = store.DevicePending
	}

	switch {
	case r.URL.Path == "/api/access/me":
		send(w, http.StatusOK, map[string]any{"status": status, "name": name})
	case navigation:
		w.Header().Set("Content-Type", "text/html; charset=utf-8")
		w.Header().Set("Cache-Control", "no-store")
		w.WriteHeader(http.StatusForbidden)
		link := ""
		if address := s.appAddress(r); address != "" && status == store.DevicePending {
			link = appLink(address, "")
		}
		w.Write([]byte(waitingPage(status, name, link)))
	default:
		send(w, http.StatusForbidden, map[string]any{"error": notAdmitted(status), "approval": cmp.Or(status, "needed")})
	}
	return false
}

func notAdmitted(status string) string {
	switch status {
	case store.DeviceDenied:
		return "The host declined this device. They can remove it in Settings to let it ask again."
	case "full":
		return "Too many devices are waiting. Ask the host to clear the list."
	}
	return "this device is waiting for the host to accept it"
}

func (s *Server) requestAccess(w http.ResponseWriter, r *http.Request, id, name string) string {
	a := &s.approvals
	a.asking.Lock()
	defer a.asking.Unlock()
	a.mu.Lock()
	before, known := a.status[id]
	seen, full := a.seen[id], a.full()
	a.mu.Unlock()
	if before == store.DevicePending || before == store.DeviceDenied {
		return before
	}
	if full {
		return "full"
	}
	if !known && s.deniedAddr(r) {
		return store.DeviceDenied
	}
	addr := clientAddr(r)
	if id == "" && addr != "" && s.store.PendingFrom(r.Context(), addr, name) {
		return store.DevicePending
	}
	if id == "" {
		secret := NewAccessToken()
		keepCookie(w, r, deviceCookie, secret)
		id = deviceID(secret)
	}
	if err := s.store.RequestAccess(r.Context(), id, name, addr); err != nil {
		s.log.Warn("record access request", "err", err)
		return "full"
	}
	a.mu.Lock()
	if a.status[id] == before && a.seen[id].Equal(seen) {
		a.status[id] = store.DevicePending
	}
	a.mu.Unlock()
	s.log.Info("device asks for access", "device", name, "addr", addr)
	return store.DevicePending
}

func (a *approvals) full() bool {
	pending := 0
	for _, st := range a.status {
		if st == store.DevicePending {
			pending++
		}
	}
	return pending >= maxPending
}

func (s *Server) asksAlongside(r *http.Request, name string) bool {
	a := &s.approvals
	a.mu.Lock()
	full := a.full()
	a.mu.Unlock()
	addr := clientAddr(r)
	return !full && addr != "" && !s.deniedAddr(r) && s.store.PendingFrom(r.Context(), addr, name)
}

const deniedFor = 24 * time.Hour

func (s *Server) deniedAddr(r *http.Request) bool {
	addr := clientAddr(r)
	if addr == "" {
		return false
	}
	devices, err := s.store.Devices(r.Context())
	if err != nil {
		return false
	}
	for _, d := range devices {
		if d.Status == store.DeviceDenied && d.Addr == addr && time.Since(time.Unix(d.DecidedAt, 0)) < deniedFor {
			return true
		}
	}
	return false
}

func deviceName(ua string) string {
	pick := func(names ...string) string {
		for i := 0; i < len(names); i += 2 {
			if strings.Contains(ua, names[i]) {
				return names[i+1]
			}
		}
		return ""
	}
	system := pick("Android", "Android", "iPhone", "iPhone", "iPad", "iPad", "Windows", "Windows",
		"Mac", "Mac", "CrOS", "ChromeOS", "Linux", "Linux")
	browser := pick("Yoru/", "Yoru app",
		"Firefox", "Firefox", "Edg", "Edge", "OPR", "Opera", "SamsungBrowser", "Samsung Internet",
		"Chrome", "Chrome", "Safari", "Safari")
	switch {
	case system != "" && browser != "":
		return browser + " on " + system
	case system+browser != "":
		return system + browser
	}
	return "Unknown device"
}

func (s *Server) accessMe(w http.ResponseWriter, r *http.Request) {
	send(w, http.StatusOK, map[string]any{"status": store.DeviceApproved})
}

type listedDevice struct {
	store.Device
	SeenAt int64 `json:"seenAt,omitempty"`
}

func (s *Server) accessDevices(w http.ResponseWriter, r *http.Request) {
	devices, err := s.store.Devices(r.Context())
	if err != nil {
		s.fail(w, "devices", err)
		return
	}
	a := &s.approvals
	a.mu.Lock()
	s.loadApprovals(r.Context())
	mode := a.mode
	listed := make([]listedDevice, len(devices))
	for i, d := range devices {
		listed[i].Device = d
		if mode == approvalOff || d.Status != store.DeviceApproved {
			continue
		}
		if used := a.used[d.ID]; !used.IsZero() {
			listed[i].SeenAt = used.Unix()
		}
		if mode == approvalAlways && time.Since(a.seen[d.ID]) > approvalIdle {
			listed[i].Status = "lapsed"
		}
	}
	a.mu.Unlock()
	send(w, http.StatusOK, map[string]any{
		"mode": mode, "devices": listed, "idleMinutes": int(approvalIdle.Minutes()),
	})
}

func (s *Server) setApproval(w http.ResponseWriter, r *http.Request) {
	var body struct {
		Mode string `json:"mode"`
	}
	if !decode(w, r, &body) {
		return
	}
	if body.Mode != approvalOff && body.Mode != approvalOnce && body.Mode != approvalAlways {
		send(w, http.StatusBadRequest, map[string]any{"error": "mode is off, once or always"})
		return
	}
	if err := s.store.SetSetting(r.Context(), approvalSetting, body.Mode); err != nil {
		s.fail(w, "set approval", err)
		return
	}
	a := &s.approvals
	a.mu.Lock()
	s.loadApprovals(r.Context())
	was := a.mode
	a.mode = body.Mode
	a.mu.Unlock()
	if (was == "" || was == approvalOff) && body.Mode != approvalOff {
		if err := s.store.DeleteAnonymousPairedPush(r.Context()); err != nil {
			s.log.Warn("stop alerts of devices paired before approval", "err", err)
		}
	}
	send(w, http.StatusOK, map[string]any{"mode": body.Mode})
}

func (a *approvals) hadAccess(id string) bool {
	return a.status[id] == store.DeviceApproved || a.status[id] == store.DevicePending && !a.seen[id].IsZero()
}

func (s *Server) gated(ctx context.Context) bool {
	a := &s.approvals
	a.mu.Lock()
	defer a.mu.Unlock()
	s.loadApprovals(ctx)
	return a.mode != approvalOff
}

func (s *Server) decideDevice(w http.ResponseWriter, r *http.Request) {
	id := r.PathValue("id")
	var body struct {
		Status string `json:"status"`
	}
	if !decode(w, r, &body) {
		return
	}
	if body.Status != store.DeviceApproved && body.Status != store.DeviceDenied {
		send(w, http.StatusBadRequest, map[string]any{"error": "status is approved or denied"})
		return
	}
	a := &s.approvals
	a.mu.Lock()
	defer a.mu.Unlock()
	s.loadApprovals(r.Context())
	if _, known := a.status[id]; !known {
		send(w, http.StatusNotFound, map[string]any{"error": "no such device"})
		return
	}
	if err := s.store.DecideDevice(r.Context(), id, body.Status); err != nil {
		s.fail(w, "decide device", err)
		return
	}
	if body.Status == store.DeviceDenied {
		if a.hadAccess(id) {
			s.cutDevice(id)
		}
		if err := s.store.DeleteDevicePush(r.Context(), id); err != nil {
			s.log.Warn("stop a declined device's alerts", "err", err)
		}
	}
	a.status[id] = body.Status
	a.seen[id] = time.Now()
	send(w, http.StatusOK, map[string]any{"status": body.Status})
}

func (s *Server) removeDevice(w http.ResponseWriter, r *http.Request) {
	id := r.PathValue("id")
	a := &s.approvals
	a.mu.Lock()
	defer a.mu.Unlock()
	s.loadApprovals(r.Context())
	if err := s.store.DeleteDevice(r.Context(), id); err != nil {
		s.fail(w, "remove device", err)
		return
	}
	if a.hadAccess(id) {
		s.cutDevice(id)
	}
	if err := s.store.DeleteDevicePush(r.Context(), id); err != nil {
		s.log.Warn("stop a removed device's alerts", "err", err)
	}
	delete(a.status, id)
	delete(a.seen, id)
	delete(a.used, id)
	send(w, http.StatusOK, map[string]any{"removed": true})
}

func waitingPage(status, name, link string) string {
	app := ""
	if link != "" {
		app = `<p id="app"><a href="` + html.EscapeString(link) + `">Use the Yoru app instead</a></p>
<script>if(!navigator.maxTouchPoints)document.getElementById('app').hidden=true</script>`
	}
	title, detail := "Waiting for the host", "Ask the person running Yoru to accept this device. This page opens Yoru as soon as they do."
	changed := `s&&s!=='` + status + `'`
	switch status {
	case store.DevicePending:
		changed = `s!=='` + status + `'`
	case store.DeviceDenied:
		title, detail = "Access declined", "The host declined this device. They can remove it from Settings to let it ask again."
	case "full":
		title, detail = "Too many requests", "Too many devices are waiting. Ask the host to clear the list in Settings, then reload."
	}
	return `<!doctype html><html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1"><meta name="theme-color" content="#0b0c10">
<title>Yoru</title><style>
html{scrollbar-width:thin;scrollbar-color:#1e212a #0b0c10}
body{margin:0;min-height:100vh;display:grid;place-items:center;background:#0b0c10;color:#d6dbe6;font:16px/1.5 system-ui,sans-serif}
main{max-width:22rem;padding:2rem;text-align:center}h1{font-size:1.25rem;margin:0 0 .5rem}p{margin:0;color:#8b93a7}
code{display:inline-block;margin-top:1rem;padding:.25rem .6rem;border-radius:.4rem;background:#151822;color:#d6dbe6}
a{display:inline-flex;align-items:center;min-height:44px;margin-top:1rem;color:#d6dbe6}a:focus-visible{outline:2px solid #fff;outline-offset:3px}
</style></head><body><main><h1>` + title + `</h1><p>` + detail + `</p><code>` + html.EscapeString(name) + `</code>` + app + `</main>
<script>setInterval(async()=>{try{const r=await fetch('/api/access/me',{cache:'no-store'});if(r.status===401)return location.reload();
const s=(await r.json()).status;if(!(` + changed + `))return;
const u=new URL(location.href),t=u.searchParams.get('token');if(s!=='approved'||!t)return location.reload();
try{localStorage.setItem('yoru.token',t)}catch{}u.searchParams.delete('token');location.replace(u)}catch{}},3000)</script></body></html>`
}
