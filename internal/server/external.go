package server

import (
	"context"
	"crypto/hmac"
	"crypto/sha256"
	"encoding/base64"
	"encoding/json"
	"errors"
	"mime"
	"net"
	"net/http"
	"net/http/httputil"
	"net/url"
	"os"
	"path"
	"path/filepath"
	"regexp"
	"strconv"
	"strings"
	"sync/atomic"
	"time"

	"yoru/internal/store"
)

const externalFor = 12 * time.Hour

type grant struct {
	Source  string `json:"s"`
	Expires int64  `json:"e"`
	Quality string `json:"q,omitempty"`
	Device  string `json:"d,omitempty"`
	Epoch   int64  `json:"n,omitempty"`
}

const hostGrant = "host"

func (s *Server) newGrant(r *http.Request, source string, expires time.Time) grant {
	g := grant{Source: source, Expires: expires.Unix()}
	if fromHost(r) {
		g.Device = hostGrant
		return g
	}
	a := &s.approvals
	a.mu.Lock()
	defer a.mu.Unlock()
	s.loadApprovals(r.Context())
	if id := requestDevice(r); a.mode != approvalOff && a.status[id] == store.DeviceApproved {
		g.Device, g.Epoch = id, s.grantEpoch.Load()
	}
	return g
}

func (s *Server) grantCut(g grant) bool {
	if g.Device == "" {
		return g.Epoch != s.grantEpoch.Load()
	}
	cut, was := s.grantCuts.Load(g.Device)
	return was && g.Epoch < cut.(int64)
}

func (s *Server) grantKey() []byte {
	m := hmac.New(sha256.New, s.grantSecret)
	m.Write([]byte(s.accessToken()))
	return m.Sum(nil)
}

func (s *Server) signGrant(g grant) string {
	if g.Device == "" {
		g.Epoch = s.grantEpoch.Load()
	}
	payload, _ := json.Marshal(g)
	body := base64.RawURLEncoding.EncodeToString(payload)
	m := hmac.New(sha256.New, s.grantKey())
	m.Write([]byte(body))
	return body + "." + base64.RawURLEncoding.EncodeToString(m.Sum(nil))
}

func (s *Server) openGrant(token string, now time.Time) (grant, bool) {
	body, sig, ok := strings.Cut(token, ".")
	if !ok {
		return grant{}, false
	}
	m := hmac.New(sha256.New, s.grantKey())
	m.Write([]byte(body))
	got, err := base64.RawURLEncoding.DecodeString(sig)
	if err != nil || !hmac.Equal(got, m.Sum(nil)) {
		return grant{}, false
	}
	payload, err := base64.RawURLEncoding.DecodeString(body)
	var g grant
	if err != nil || json.Unmarshal(payload, &g) != nil || now.Unix() >= g.Expires || s.grantCut(g) {
		return grant{}, false
	}
	return g, true
}

var engineFileRoute = regexp.MustCompile(`^/torrents/(\d+)/stream/(\d+)$`)

var (
	errDownloadGone  = errors.New("that download is gone")
	errUnknownSource = errors.New("unrecognised source")
)

func (s *Server) sourceName(ctx context.Context, source string) (string, error) {
	if p, ok := s.localSource(ctx, source); ok {
		return filepath.Base(p), nil
	}
	if !s.engineSource(source) || s.engine == nil {
		return "", errUnknownSource
	}
	u, err := url.Parse(source)
	if err != nil {
		return "", errUnknownSource
	}
	m := engineFileRoute.FindStringSubmatch(u.Path)
	if m == nil {
		return "", errUnknownSource
	}
	id, _ := strconv.Atoi(m[1])
	file, _ := strconv.Atoi(m[2])
	d, err := s.engine.Details(ctx, id)
	if err != nil || file >= len(d.Files) {
		return "", errDownloadGone
	}
	return path.Base(strings.ReplaceAll(d.Files[file].Name, `\`, "/")), nil
}

func (s *Server) externalLink(w http.ResponseWriter, r *http.Request) {
	var body struct {
		Source string `json:"source"`
	}
	if !decode(w, r, &body) {
		return
	}
	name, err := s.sourceName(r.Context(), body.Source)
	switch {
	case errors.Is(err, errDownloadGone):
		send(w, http.StatusNotFound, map[string]any{"error": err.Error()})
		return
	case err != nil:
		send(w, http.StatusBadRequest, map[string]any{"error": err.Error()})
		return
	}

	expires := time.Now().Add(externalFor)
	origin := requestOrigin(r)
	if u, err := url.Parse(origin); err == nil && loopbackHost(u.Host) && s.bound() {
		if lan := lanAddrs(); len(lan) > 0 {
			origin = "http://" + net.JoinHostPort(lan[0], s.port())
		}
	}
	link := origin + "/x/" + s.signGrant(s.newGrant(r, body.Source, expires)) +
		"/" + url.PathEscape(name)
	send(w, http.StatusOK, map[string]any{"url": link, "name": name, "expires": expires.UTC().Format(time.RFC3339)})
}

type linkRead struct {
	open   int
	sentAt atomic.Int64
}

var (
	linkLinger = 2 * time.Minute
	linkPaused = 10 * time.Minute
)

func (s *Server) readingLink(w http.ResponseWriter, source string) (http.ResponseWriter, func()) {
	s.linkMu.Lock()
	defer s.linkMu.Unlock()
	if s.links == nil {
		s.links = map[string]*linkRead{}
	}
	l := s.links[source]
	if l == nil {
		l = &linkRead{}
		s.links[source] = l
	}
	l.open++
	l.sentAt.Store(time.Now().Unix())
	return sentWriter{w, &l.sentAt}, func() {
		s.linkMu.Lock()
		defer s.linkMu.Unlock()
		l.open--
		l.sentAt.Store(time.Now().Unix())
	}
}

func (s *Server) linkSources() (reading []string) {
	s.linkMu.Lock()
	defer s.linkMu.Unlock()
	for source, l := range s.links {
		quiet := time.Since(time.Unix(l.sentAt.Load(), 0))
		if quiet < linkLinger || l.open > 0 && quiet < linkPaused {
			reading = append(reading, source)
		} else if l.open == 0 {
			delete(s.links, source)
		}
	}
	return reading
}

func (s *Server) externalNow(w http.ResponseWriter, _ *http.Request) {
	s.linkMu.Lock()
	defer s.linkMu.Unlock()
	phase := "over"
	for _, l := range s.links {
		if time.Since(time.Unix(l.sentAt.Load(), 0)) < linkLinger {
			phase = "playing"
			break
		}
		if l.open > 0 {
			phase = "paused"
		}
	}
	send(w, http.StatusOK, map[string]any{"phase": phase})
}

func (s *Server) leaveLater(animeID, episode int) {
	id := sessionID(animeID, episode)
	s.linkMu.Lock()
	defer s.linkMu.Unlock()
	if s.leaving[id] {
		return
	}
	if s.leaving == nil {
		s.leaving = map[string]bool{}
	}
	s.leaving[id] = true
	time.AfterFunc(linkLinger, func() {
		s.linkMu.Lock()
		delete(s.leaving, id)
		s.linkMu.Unlock()
		if s.streaming(animeID, episode) {
			return
		}
		ctx, cancel := detached(30 * time.Second)
		defer cancel()
		s.leftEpisode(ctx, id, animeID, episode)
	})
}

func (s *Server) externalStream(w http.ResponseWriter, r *http.Request) {
	g, ok := s.openGrant(r.PathValue("grant"), time.Now())
	if !ok {
		http.Error(w, "this link has expired; open the episode in the app again from Yoru", http.StatusForbidden)
		return
	}
	file, engine, watching := s.linked(r.Context(), g.Source)
	if watching && file == "" && engine == "" {
		http.Error(w, "this watch session has ended; open the episode again", http.StatusGone)
		return
	}
	w, done := s.serving(w)
	defer done()
	if !watching {
		var left func()
		w, left = s.readingLink(w, g.Source)
		defer left()
	}
	save := func(h http.Header) {
		if r.URL.Query().Get("download") == "1" {
			h.Set("Content-Disposition", mime.FormatMediaType("attachment", map[string]string{"filename": r.PathValue("name")}))
		}
	}
	if file != "" {
		f, err := os.Open(file)
		if err != nil {
			http.Error(w, "file unavailable", http.StatusNotFound)
			return
		}
		defer f.Close()
		var changed time.Time
		if info, err := f.Stat(); err == nil {
			changed = info.ModTime()
		}
		save(w.Header())
		w.Header().Set("Content-Type", videoType(file))
		http.ServeContent(w, r, filepath.Base(file), changed, f)
		return
	}
	if engine == "" {
		http.Error(w, "file unavailable", http.StatusNotFound)
		return
	}
	target, _ := url.Parse(engine)
	proxy := &httputil.ReverseProxy{
		Rewrite: func(pr *httputil.ProxyRequest) {
			pr.Out.URL = target
			pr.Out.Host = target.Host
			for _, h := range []string{"Origin", "Referer", "Cookie", "Sec-Fetch-Site", "Sec-Fetch-Mode", "Sec-Fetch-Dest"} {
				pr.Out.Header.Del(h)
			}
			s.engine.Sign(pr.Out)
		},
		ModifyResponse: func(res *http.Response) error {
			save(res.Header)
			if res.StatusCode < http.StatusMultipleChoices {
				res.Header.Set("Content-Type", videoType(r.PathValue("name")))
			}
			return nil
		},
	}
	proxy.ServeHTTP(w, r)
}
