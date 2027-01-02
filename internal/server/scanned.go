package server

import (
	"html"
	"net"
	"net/http"
	"net/url"
	"strings"
	"time"

	"yoru/internal/update"
)

func mayBeAndroid(agent string) bool {
	return strings.Contains(agent, "Android") || strings.Contains(agent, "X11; Linux")
}

func (s *Server) appAddress(r *http.Request) string {
	if !mayBeAndroid(r.UserAgent()) || relayed(r) || awayFromHome(clientAddr(r)) {
		return ""
	}
	if r.TLS != nil {
		if addrs := lanAddrs(); len(addrs) > 0 {
			return net.JoinHostPort(addrs[0], s.port())
		}
		return ""
	}
	if _, _, err := net.SplitHostPort(r.Host); err == nil {
		return r.Host
	}
	return r.Host + ":80"
}

func appLink(address, key string) string {
	link := "yoru://connect?pc=" + url.QueryEscape(address)
	if key != "" {
		link += "&key=" + url.QueryEscape(key)
	}
	return link
}

func (s *Server) scannedKey(r *http.Request) string {
	if s.gated(r.Context()) {
		return ""
	}
	now, addr := time.Now(), clientAddr(r)
	s.pairMu.Lock()
	defer s.pairMu.Unlock()
	s.expirePairs(now)
	for secret, p := range s.pairs {
		if p.scanned && p.addr == addr {
			return secret
		}
	}
	secret, p := s.newPairing(r, now, true)
	if p == nil {
		return ""
	}
	p.approved, p.scanned = true, true
	return secret
}

func (s *Server) offersApp(w http.ResponseWriter, r *http.Request, token string) bool {
	query := r.URL.Query()
	if !pageLoad(r) || r.URL.Path != "/" || len(query) != 1 || query.Get("token") != token {
		return false
	}
	address := s.appAddress(r)
	if address == "" {
		return false
	}
	w.Header().Set("Content-Type", "text/html; charset=utf-8")
	w.Header().Set("Cache-Control", "no-store")
	w.Header().Set("Referrer-Policy", "no-referrer")
	w.Write([]byte(scannedPage(appLink(address, s.scannedKey(r)), token)))
	return true
}

func scannedPage(link, token string) string {
	return `<!doctype html><html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1"><meta name="theme-color" content="#0b0c10">
<title>Yoru</title><style>
body{margin:0;min-height:100vh;display:grid;place-items:center;background:#0b0c10;color:#d6dbe6;font:16px/1.5 system-ui,sans-serif}
main{width:min(20rem,100vw - 3rem);padding:1.5rem 0;text-align:center}h1{font-size:1.5rem;margin:0 0 .5rem}p{margin:0;color:#8b93a7}
.go{display:flex;align-items:center;justify-content:center;min-height:52px;margin-top:.75rem;border-radius:.75rem;background:#1e212a;color:#fff;font-weight:600;text-decoration:none}
.app{margin-top:1.5rem;background:#2b6cdf;color:#fff}#none{margin-top:1.25rem}#none a{display:inline-flex;align-items:center;min-height:44px;color:#d6dbe6}
a:focus-visible{outline:2px solid #fff;outline-offset:3px}
</style></head><body data-token="` + html.EscapeString(token) + `"><main><h1>Open Yoru</h1><p>Your PC's Yoru, on this device.</p>
<a class="go app" href="` + html.EscapeString(link) + `">Open in the Yoru app</a><a class="go" href="/">Use the browser</a>
<div id="none" role="status" hidden><p>Nothing opened? This device needs the Yoru app first.</p><a href="https://github.com/` + update.Repo + `/releases/latest">Get the app</a></div></main>
<script>try{localStorage.setItem('yoru.token',document.body.dataset.token)}catch{}
if(!navigator.maxTouchPoints)location.replace('/')
document.querySelector('.app').addEventListener('click',()=>setTimeout(()=>{if(!document.hidden)document.getElementById('none').hidden=false},2000))</script></body></html>`
}
