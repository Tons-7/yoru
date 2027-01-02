package server

import (
	"fmt"
	"net/http"
	"regexp"
)

var roomLink = regexp.MustCompile(`^https?://[^/\s?#@]+/together/[a-z0-9]{6}\?k=[A-Za-z0-9_-]{1,200}$`)

func roomToOpen(r *http.Request) string {
	if r.Method != http.MethodGet || r.URL.Path != "/open" || !fromHost(r) {
		return ""
	}
	switch r.Header.Get("Sec-Fetch-Dest") {
	case "", "document":
	case "empty":
		if r.Header.Get("Sec-Fetch-Site") != "same-origin" {
			return ""
		}
	default:
		return ""
	}
	link := r.URL.Query().Get("url")
	if !roomLink.MatchString(link) {
		return ""
	}
	return link
}

func (s *Server) opensRoomInApp(w http.ResponseWriter, r *http.Request) bool {
	link := roomToOpen(r)
	if link == "" || !s.desktop.Here() {
		return false
	}
	if err := s.desktop.Open(r.Context(), link); err != nil {
		s.log.Warn("open the room in the app", "err", err)
		return false
	}
	w.Header().Set("Content-Type", "text/html; charset=utf-8")
	w.Header().Set("Cache-Control", "no-store")
	fmt.Fprint(w, `<!doctype html><html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1"><meta name="theme-color" content="#0b0c10">
<title>Opened in Yoru</title><style>
body{margin:0;min-height:100vh;display:grid;place-items:center;background:#0b0c10;color:#d6dbe6;font:18px/1.5 system-ui,sans-serif}
main{max-width:32rem;padding:2rem;text-align:center}h1{font-size:1.5rem;margin:0 0 .75rem}p{margin:0;color:#8b93a7}
</style></head><body><main><h1>The room is open in Yoru</h1><p>You can close this page.</p></main></body></html>`)
	return true
}
