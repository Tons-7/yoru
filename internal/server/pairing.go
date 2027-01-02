package server

import (
	"cmp"
	"crypto/rand"
	"html"
	"maps"
	"net/http"
	"strings"
	"time"

	"yoru/internal/store"
)

const (
	pairCookie   = "yoru_pair"
	pairFor      = 10 * time.Minute
	maxPairing   = 20
	pairPerAddr  = 3
	pairAlphabet = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789"
)

type pairing struct {
	code     string
	name     string
	addr     string
	created  time.Time
	approved bool
	app      bool
	scanned  bool
	carry    *carryAsk
}

func newPairCode() string {
	b := make([]byte, 6)
	rand.Read(b)
	for i := range b {
		b[i] = pairAlphabet[int(b[i])%len(pairAlphabet)]
	}
	return string(b)
}

func normalPairCode(typed string) string {
	return strings.Map(func(r rune) rune {
		if r == '-' || r == ' ' {
			return -1
		}
		return r
	}, strings.ToUpper(strings.TrimSpace(typed)))
}

func (s *Server) expirePairs(now time.Time) {
	old := func(_ string, p *pairing) bool { return now.Sub(p.created) > pairFor }
	maps.DeleteFunc(s.pairs, old)
	maps.DeleteFunc(s.paired, old)
}

func (s *Server) pairOf(r *http.Request, now time.Time) (string, *pairing) {
	s.expirePairs(now)
	secret, app := strings.CutPrefix(r.Header.Get("Authorization"), "Bearer ")
	if !app {
		c, err := r.Cookie(pairCookie)
		if err != nil {
			return "", nil
		}
		secret = c.Value
	}
	if p := s.pairs[secret]; p != nil && p.app == app && p.carry == nil {
		return secret, p
	}
	return "", nil
}

func (s *Server) newPairing(r *http.Request, now time.Time, app bool) (string, *pairing) {
	addr := clientAddr(r)
	from := 0
	for _, other := range s.pairs {
		if other.addr == addr {
			from++
		}
	}
	if len(s.pairs) >= maxPairing || from >= pairPerAddr {
		return "", nil
	}
	secret := NewAccessToken()
	p := &pairing{code: newPairCode(), name: deviceName(r.UserAgent()), addr: addr, created: now, app: app}
	s.pairs[secret] = p
	s.log.Info("device asks to pair", "device", p.name, "addr", addr)
	return secret, p
}

func (s *Server) pairAsk(w http.ResponseWriter, r *http.Request) {
	switch {
	case fromHost(r):
		send(w, http.StatusConflict, map[string]any{
			"error": "The computer running Yoru needs no pairing.", "code": "host",
		})
		return
	case r.Header.Get("Origin") != "" || r.Header.Get("Sec-Fetch-Site") != "" || r.Header.Get("Sec-Fetch-Mode") != "":
		send(w, http.StatusForbidden, map[string]any{"error": "not for browsers"})
		return
	case s.accessToken() == "":
		send(w, http.StatusServiceUnavailable, map[string]any{"error": "remote access is not configured"})
		return
	}
	now := time.Now()
	s.pairMu.Lock()
	secret, p := s.pairOf(r, now)
	if p == nil {
		secret, p = s.newPairing(r, now, true)
	}
	s.pairMu.Unlock()
	if p == nil {
		send(w, http.StatusTooManyRequests, map[string]any{
			"error": "Too many devices are waiting to pair. Try again in a few minutes.",
		})
		return
	}
	send(w, http.StatusOK, map[string]any{
		"code": p.code[:3] + "-" + p.code[3:], "secret": secret, "name": p.name,
		"seconds": int(p.created.Add(pairFor).Sub(now).Seconds()), "hostOnly": s.gated(r.Context()),
	})
}

func (s *Server) pairPage(w http.ResponseWriter, r *http.Request) {
	now := time.Now()
	s.pairMu.Lock()
	_, p := s.pairOf(r, now)
	if p == nil {
		var secret string
		if secret, p = s.newPairing(r, now, false); p != nil {
			http.SetCookie(w, &http.Cookie{
				Name: pairCookie, Value: secret, Path: "/",
				MaxAge: int(pairFor / time.Second), HttpOnly: true, Secure: secureRequest(r),
				SameSite: http.SameSiteLaxMode,
			})
		}
	}
	code, name := "", ""
	if p != nil {
		code, name = p.code, p.name
	}
	s.pairMu.Unlock()
	w.Header().Set("Content-Type", "text/html; charset=utf-8")
	w.Header().Set("Cache-Control", "no-store")
	w.WriteHeader(http.StatusUnauthorized)
	w.Write([]byte(pairingPage(code, name, s.gated(r.Context()))))
}

func (s *Server) pairWait(w http.ResponseWriter, r *http.Request) {
	now, gated := time.Now(), s.gated(r.Context())
	s.pairMu.Lock()
	secret, p := s.pairOf(r, now)
	if p != nil && p.scanned && gated {
		delete(s.pairs, secret)
		p = nil
	}
	approved := p != nil && p.approved
	name := ""
	if approved {
		name = p.name
		if p.scanned {
			name = deviceName(r.UserAgent())
			s.log.Info("device paired with a scanned code", "device", name)
		}
		delete(s.pairs, secret)
		s.paired[p.code] = p
	}
	s.pairMu.Unlock()
	switch {
	case p == nil:
		send(w, http.StatusOK, map[string]any{"status": "expired"})
	case !approved:
		send(w, http.StatusOK, map[string]any{"status": "waiting"})
	case p.app:
		device := cmp.Or(s.acceptPaired(r, name), NewAccessToken())
		send(w, http.StatusOK, map[string]any{"status": "approved", "token": s.accessToken(), "device": device})
	default:
		keepCookie(w, r, accessCookie, s.accessToken())
		if device := s.acceptPaired(r, name); device != "" {
			keepCookie(w, r, deviceCookie, device)
		}
		send(w, http.StatusOK, map[string]any{"status": "approved"})
	}
}

func (s *Server) acceptPaired(r *http.Request, name string) string {
	a := &s.approvals
	a.mu.Lock()
	defer a.mu.Unlock()
	s.loadApprovals(r.Context())
	if a.mode == approvalOff {
		return ""
	}
	secret := NewAccessToken()
	if c, err := r.Cookie(deviceCookie); err == nil {
		if _, known := a.status[deviceID(c.Value)]; known {
			secret = c.Value
		}
	}
	id := deviceID(secret)
	if err := s.store.RequestAccess(r.Context(), id, name, clientAddr(r)); err != nil {
		s.log.Warn("record a paired device", "err", err)
		return ""
	}
	if err := s.store.DecideDevice(r.Context(), id, store.DeviceApproved); err != nil {
		s.log.Warn("accept a paired device", "err", err)
		return ""
	}
	now := time.Now()
	a.status[id], a.seen[id], a.used[id] = store.DeviceApproved, now, now
	return secret
}

func (s *Server) pairApprove(w http.ResponseWriter, r *http.Request) {
	var body struct {
		Code    string `json:"code"`
		Confirm bool   `json:"confirm"`
	}
	if !decode(w, r, &body) {
		return
	}
	if !fromHost(r) && s.gated(r.Context()) {
		send(w, http.StatusForbidden, map[string]any{"error": "With device approval on, pair from the computer running Yoru."})
		return
	}
	code := normalPairCode(body.Code)
	now := time.Now()
	s.pairMu.Lock()
	defer s.pairMu.Unlock()
	s.expirePairs(now)
	for _, p := range s.pairs {
		if p.code == code && (p.carry == nil || p.carry.shared != nil) {
			if p.carry != nil {
				s.carryConfirm(w, r, p, body.Confirm)
				return
			}
			if !p.approved {
				p.approved = true
				s.log.Info("device paired with a code", "device", p.name)
			}
			send(w, http.StatusOK, map[string]any{"paired": p.name})
			return
		}
	}
	if p := s.paired[code]; p != nil {
		send(w, http.StatusOK, map[string]any{"paired": p.name})
		return
	}
	send(w, http.StatusNotFound, map[string]any{"error": "No device is showing that code. Check the letters, or start again on the other device for a new one."})
}

func pairingPage(code, name string, gated bool) string {
	where := "On a phone or computer already using Yoru"
	if gated {
		where = "On the computer running Yoru"
	}
	shown := `<p>Too many devices are waiting to pair. Try again in a few minutes.</p>
<button onclick="location.reload()" style="margin-top:1.5rem;min-height:44px;padding:0 1.25rem;border:0;border-radius:.5rem;background:#1e212a;color:#fff;font:inherit">Try again</button>`
	script := `setTimeout(()=>location.reload(),30000)`
	if code != "" {
		script = `setInterval(async()=>{try{const r=await fetch('/api/pair/wait',{cache:'no-store'});const s=(await r.json()).status;
if(s==='approved'||s==='expired')location.reload()}catch{}},3000)`
		shown = `<p>` + where + `, open Settings, then Phones and TVs, and enter this code under
Pair a device:</p><div class="code">` + code[:3] + "-" + code[3:] + `</div><p class="small">` + html.EscapeString(name) +
			` · the code lasts 10 minutes. This page opens Yoru as soon as it's entered.</p>`
	}
	return `<!doctype html><html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1"><meta name="theme-color" content="#0b0c10">
<title>Pair with Yoru</title><style>
html{scrollbar-width:thin;scrollbar-color:#1e212a #0b0c10}
body{margin:0;min-height:100vh;display:grid;place-items:center;background:#0b0c10;color:#d6dbe6;font:18px/1.5 system-ui,sans-serif}
main{max-width:30rem;padding:2rem;text-align:center}h1{font-size:1.5rem;margin:0 0 .75rem}p{margin:0;color:#8b93a7}
.code{margin:1.5rem 0;font:600 3.5rem/1 ui-monospace,monospace;letter-spacing:.15em;color:#fff}.small{font-size:.9rem}
</style></head><body><main><h1>Pair this device</h1>` + shown + `</main>
<script>` + script + `</script></body></html>`
}
