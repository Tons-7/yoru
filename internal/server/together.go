package server

import (
	"context"
	"crypto/subtle"
	"encoding/json"
	"errors"
	"fmt"
	"html"
	"net"
	"net/http"
	"net/url"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"
	"unicode"
	"unicode/utf8"

	"golang.org/x/net/websocket"

	"yoru/internal/config"
	"yoru/internal/tunnel"
)

const (
	togetherMax    = 8
	fullRoomAway   = 2 * time.Minute
	hostAway       = 2 * time.Minute
	togetherKnocks = 3
	togetherFor    = 24 * time.Hour
	togetherIdle   = 10 * time.Minute
)

var (
	roomTick    = 5 * time.Second
	roomSilence = 20 * time.Second
	reopenWait  = 5 * time.Second
)

var togetherReactions = []string{"👍", "👎", "😂", "😮", "😭", "🔥", "❤️", "👏"}

type togetherState struct {
	Playing  bool    `json:"playing"`
	Position float64 `json:"position"`

	At       int64  `json:"at"`
	AnimeID  int    `json:"animeId"`
	Episode  int    `json:"episode"`
	InfoHash string `json:"infoHash,omitempty"`
	Audio    string `json:"audio,omitempty"`

	Waiting bool `json:"waiting"`
}

func roomAudio(a string) string {
	if a == "dub" {
		return "dub"
	}
	return "sub"
}

type togetherMember struct {
	ID        string `json:"id"`
	Name      string `json:"name"`
	Host      bool   `json:"host,omitempty"`
	Ready     bool   `json:"ready"`
	Connected bool   `json:"connected"`
	Browsing  bool   `json:"browsing,omitempty"`
	Avatar    string `json:"avatar,omitempty"`
	Admitted  bool   `json:"-"`
	portrait  []byte
	pictured  string
	token     string
	skipped   bool
	feeds     []chan []byte

	gone time.Time
}

type togetherRoom struct {
	mu        sync.Mutex
	code      string
	secret    string
	base      string
	link      string
	owner     string
	tunnelled bool
	title     string
	created   time.Time
	empty     time.Time
	ended     bool
	ask       bool
	wait      bool
	anyone    bool
	state     togetherState
	members   []*togetherMember
	picks     []togetherPick
	picked    int
	shown     string
	said      int
	chats     []togetherChat
}

const (
	togetherChatsKept        = 200
	togetherReactsPerMessage = 20
	togetherQuoteLength      = 120
)

type togetherChat struct {
	ID     int
	From   string
	Member string
	Text   string
	Key    string
	Quick  bool
	Reacts []togetherReact
	Reply  *togetherQuote
}

type togetherQuote struct {
	ID     int    `json:"id"`
	From   string `json:"from"`
	Member string `json:"member"`
	Text   string `json:"text"`
}

func (c *togetherChat) quote() *togetherQuote {
	text := c.Text
	if utf8.RuneCountInString(text) > togetherQuoteLength {
		text = string([]rune(text)[:togetherQuoteLength])
	}
	return &togetherQuote{ID: c.ID, From: c.From, Member: c.Member, Text: text}
}

func (c *togetherChat) event() map[string]any {
	event := map[string]any{"type": "chat", "from": c.From, "member": c.Member, "text": c.Text, "id": c.ID}
	if c.Quick {
		event["type"] = "react"
	}
	if c.Reply != nil {
		event["reply"] = c.Reply
	}
	return event
}

type togetherReact struct {
	Emoji string            `json:"emoji"`
	By    []togetherReactor `json:"by"`
}

type togetherReactor struct {
	Member string `json:"member"`
	Name   string `json:"name"`
}

func (c *togetherChat) toggle(emoji string, m *togetherMember) bool {
	i := slices.IndexFunc(c.Reacts, func(r togetherReact) bool { return r.Emoji == emoji })
	if i < 0 {
		if len(c.Reacts) >= togetherReactsPerMessage {
			return false
		}
		c.Reacts = append(c.Reacts, togetherReact{Emoji: emoji, By: []togetherReactor{{Member: m.ID, Name: m.Name}}})
		return true
	}
	r := &c.Reacts[i]
	if j := slices.IndexFunc(r.By, func(b togetherReactor) bool { return b.Member == m.ID }); j >= 0 {
		r.By = slices.Delete(r.By, j, j+1)
		if len(r.By) == 0 {
			c.Reacts = slices.Delete(c.Reacts, i, i+1)
		}
		return true
	}
	r.By = append(r.By, togetherReactor{Member: m.ID, Name: m.Name})
	return true
}

func reactionEmoji(s string) bool {
	if s == "" || len(s) > 32 || !utf8.ValidString(s) {
		return false
	}
	symbol := false
	for _, r := range s {
		switch {
		case unicode.IsLetter(r), unicode.IsSpace(r), unicode.IsControl(r):
			return false
		case unicode.Is(unicode.Cf, r) && r != 0x200D && (r < 0xE0020 || r > 0xE007F):
			return false
		}
		symbol = symbol || unicode.Is(unicode.So, r) || r == 0x20E3
	}
	return symbol
}

type togetherPick struct {
	ID      int    `json:"id"`
	Member  string `json:"member"`
	By      string `json:"by"`
	AnimeID int    `json:"animeId"`
	Episode int    `json:"episode"`
	Title   string `json:"title"`
}

const togetherPicks = 6

func (r *togetherRoom) canPick(m *togetherMember) bool { return m.Host || r.anyone }

func (m *togetherMember) picture(dataURL string) {
	if kind, body, ok := parseAvatar(dataURL); ok {
		m.pictured, m.portrait, m.Avatar = kind, body, versionOf(dataURL)
	}
}

func (s *Server) togetherAvatar(w http.ResponseWriter, req *http.Request) {
	room := s.togetherRoom(w, req)
	if room == nil {
		return
	}
	room.mu.Lock()
	var kind string
	var body []byte
	for _, m := range room.members {
		if m.ID == req.PathValue("member") {
			kind, body = m.pictured, m.portrait
		}
	}
	room.mu.Unlock()
	if len(body) == 0 {
		send(w, http.StatusNotFound, map[string]any{"error": "no picture"})
		return
	}
	w.Header().Set("Content-Type", kind)
	w.Header().Set("X-Content-Type-Options", "nosniff")
	w.Header().Set("Cache-Control", "private, max-age=86400")
	w.Write(body)
}

func nowMillis() int64 { return time.Now().UnixMilli() }

func (st togetherState) at(now int64) float64 {
	if !st.Playing {
		return st.Position
	}
	return st.Position + float64(now-st.At)/1000
}

func (r *togetherRoom) member(id, token string) *togetherMember {
	for _, m := range r.members {
		if m.ID == id && subtle.ConstantTimeCompare([]byte(m.token), []byte(token)) == 1 {
			return m
		}
	}
	return nil
}

func (r *togetherRoom) view() map[string]any {
	members := []*togetherMember{}
	for _, m := range r.members {
		if m.Admitted {
			members = append(members, m)
		}
	}
	picks := r.picks
	if picks == nil {
		picks = []togetherPick{}
	}
	return map[string]any{"type": "room", "code": r.code, "title": r.title, "ask": r.ask, "wait": r.wait,
		"anyone": r.anyone, "picks": picks, "state": r.state, "members": members, "said": r.said, "now": nowMillis()}
}

func (r *togetherRoom) keepChat(chat togetherChat) {
	r.chats = append(r.chats, chat)
	same, oldest := 0, -1
	for i, c := range r.chats {
		if c.Quick != chat.Quick {
			continue
		}
		if same++; oldest < 0 {
			oldest = i
		}
	}
	if same > togetherChatsKept {
		r.chats = slices.Delete(r.chats, oldest, oldest+1)
	}
}

func (r *togetherRoom) missed(heard int) [][]byte {
	var out [][]byte
	for _, c := range r.chats {
		if c.ID <= heard {
			continue
		}
		event := c.event()
		if len(c.Reacts) > 0 {
			event["reacts"] = c.Reacts
		}
		raw, _ := json.Marshal(event)
		out = append(out, raw)
	}
	return out
}

func (r *togetherRoom) statuses() string {
	var b strings.Builder
	for _, m := range r.members {
		fmt.Fprintf(&b, "%s:%t%t%t;", m.ID, m.Connected, m.Ready, m.Browsing)
	}
	return b.String()
}

func (r *togetherRoom) sendView() {
	r.shown = r.statuses()
	r.send(r.view())
}

func (r *togetherRoom) send(event map[string]any, to ...*togetherMember) {
	event["now"] = nowMillis()
	raw, _ := json.Marshal(event)
	targets := to
	if len(to) == 0 {
		for _, m := range r.members {
			if m.Admitted && m.Connected {
				targets = append(targets, m)
			}
		}
	}
	for _, m := range targets {
		for _, feed := range m.feeds {
			select {
			case feed <- raw:
			default:
			}
		}
	}
}

func (r *togetherRoom) over() bool {
	return r.ended || time.Since(r.created) > togetherFor || !r.empty.IsZero() && time.Since(r.empty) > togetherIdle
}

func (r *togetherRoom) noteEmpty() {
	if slices.ContainsFunc(r.members, (*togetherMember).present) {
		r.empty = time.Time{}
	} else if r.empty.IsZero() {
		r.empty = time.Now()
	}
}

func (r *togetherRoom) host() *togetherMember {
	for _, m := range r.members {
		if m.Host {
			return m
		}
	}
	return nil
}

func (r *togetherRoom) tidy() {
	var over []*togetherMember
	r.members = slices.DeleteFunc(r.members, func(m *togetherMember) bool {
		if m.Connected || m.gone.IsZero() {
			return false
		}
		wait := 30 * time.Minute
		if !m.Admitted {
			wait = 10 * time.Minute
		}
		if time.Since(m.gone) <= wait {
			return false
		}
		over = append(over, m)
		return true
	})
	for _, m := range over {
		r.unknock(m)
	}
	if r.host() != nil {
		return
	}
	i := slices.IndexFunc(r.members, (*togetherMember).present)
	if i < 0 {
		i = slices.IndexFunc(r.members, func(m *togetherMember) bool { return m.Admitted })
	}
	if i < 0 {
		return
	}
	if !slices.ContainsFunc(r.members, func(m *togetherMember) bool { return m.ID == r.owner }) {
		r.owner = r.members[i].ID
	}
	r.hostIs(r.members[i])
}

func (r *togetherRoom) hostIs(m *togetherMember) {
	if host := r.host(); host != nil {
		host.Host = false
	}
	m.Host = true
	r.knocksTo(m)
	r.tellLink()
}

func (r *togetherRoom) passOn() {
	host := r.host()
	if host == nil || host.Connected || host.gone.IsZero() || time.Since(host.gone) < hostAway {
		return
	}
	if i := slices.IndexFunc(r.members, (*togetherMember).present); i >= 0 {
		r.hostIs(r.members[i])
		r.sendView()
	}
}

func (r *togetherRoom) tellLink() {
	if host := r.host(); r.link != "" && host != nil && host.Connected {
		r.send(map[string]any{"type": "link", "link": r.link}, host)
		r.link = ""
	}
}

func (r *togetherRoom) knocksTo(host *togetherMember) {
	if !r.ask || host == nil {
		return
	}
	for _, o := range r.members {
		if !o.Admitted {
			r.send(map[string]any{"type": "knock", "member": o.ID, "name": o.Name}, host)
		}
	}
}

func (r *togetherRoom) unknock(m *togetherMember) {
	if host := r.host(); host != nil && !m.Admitted {
		r.send(map[string]any{"type": "unknock", "member": m.ID}, host)
	}
}

func (m *togetherMember) present() bool { return m.Admitted && m.Connected }

func (m *togetherMember) watching() bool { return m.present() && !m.Browsing }

func (m *togetherMember) awaited() bool { return m.watching() && !m.Ready && !m.skipped }

func (r *togetherRoom) allReady() bool {
	return slices.ContainsFunc(r.members, (*togetherMember).watching) && !slices.ContainsFunc(r.members, (*togetherMember).awaited)
}

func (r *togetherRoom) loadAgain() {
	for _, m := range r.members {
		m.Ready, m.skipped = false, false
	}
}

func (r *togetherRoom) notReady() []string {
	var names []string
	for _, m := range r.members {
		if m.awaited() {
			names = append(names, m.Name)
		}
	}
	return names
}

func (r *togetherRoom) play(force bool) {
	if r.wait && !force && !r.allReady() {
		r.state.Waiting = true
		return
	}
	r.state.Playing, r.state.Waiting, r.state.At = true, false, nowMillis()
}

func (s *Server) togetherRoom(w http.ResponseWriter, req *http.Request) *togetherRoom {
	s.togetherMu.Lock()
	s.expireRooms()
	room := s.rooms[req.PathValue("code")]
	s.togetherMu.Unlock()
	if room == nil || subtle.ConstantTimeCompare([]byte(room.secret), []byte(req.URL.Query().Get("k"))) != 1 {
		send(w, http.StatusNotFound, map[string]any{"error": "This room has ended, or the link is wrong."})
		return nil
	}
	return room
}

func togetherCORS(w http.ResponseWriter) {
	w.Header().Set("Access-Control-Allow-Origin", "*")
	w.Header().Set("Access-Control-Allow-Headers", "Content-Type")
	w.Header().Set("Access-Control-Allow-Methods", "GET, POST, OPTIONS")
}

func (s *Server) roomRoutes(mux *http.ServeMux) {
	mux.HandleFunc("GET /api/together/{code}", s.togetherInfo)
	mux.HandleFunc("POST /api/together/{code}/join", s.joinTogether)
	mux.HandleFunc("GET /api/together/{code}/socket", s.togetherSocket)
	mux.HandleFunc("GET /api/together/{code}/avatar/{member}", s.togetherAvatar)
	mux.HandleFunc("POST /api/together/{code}/act", s.togetherAct)
	mux.HandleFunc("OPTIONS /api/together/{code}/{rest...}", s.togetherOptions)
	mux.HandleFunc("OPTIONS /api/together/{code}", s.togetherOptions)
	mux.HandleFunc("GET /together/{code}", s.togetherPage)
}

func (s *Server) SetTunnel(t *tunnel.Tunnel) {
	s.tunnel = t
	if t != nil {
		t.OnDrop(s.reopenTunnel)
	}
}

func (s *Server) roomAddress() (string, error) {
	s.roomMu.Lock()
	defer s.roomMu.Unlock()
	if s.roomLn == nil {
		ln, err := net.Listen("tcp", "127.0.0.1:0")
		if err != nil {
			return "", err
		}
		mux := http.NewServeMux()
		s.roomRoutes(mux)
		s.roomSrv = &http.Server{Handler: mux, ReadHeaderTimeout: 10 * time.Second}
		go s.roomSrv.Serve(ln)
		s.roomLn = ln
	}
	return "http://" + s.roomLn.Addr().String(), nil
}

func (s *Server) closeRoomAddress() {
	s.roomMu.Lock()
	defer s.roomMu.Unlock()
	if s.roomSrv != nil {
		s.roomSrv.Close()
		s.roomSrv, s.roomLn = nil, nil
	}
}

var tunnelEmptyCheck = time.Minute

func (s *Server) closeTunnelWhenEmpty() {
	s.togetherMu.Lock()
	defer s.togetherMu.Unlock()
	if s.tunnelWatched {
		return
	}
	s.tunnelWatched = true
	go func() {
		for {
			time.Sleep(tunnelEmptyCheck)
			s.togetherMu.Lock()
			s.expireRooms()
			if len(s.rooms) == 0 && s.roomsOpening == 0 {
				s.tunnel.Close()
				s.closeRoomAddress()
				s.tunnelWatched = false
				s.togetherMu.Unlock()
				return
			}
			s.togetherMu.Unlock()
		}
	}()
}

func (s *Server) togetherOptions(w http.ResponseWriter, _ *http.Request) {
	togetherCORS(w)
	w.WriteHeader(http.StatusNoContent)
}

func (s *Server) createTogether(w http.ResponseWriter, req *http.Request) {
	var body struct {
		AnimeID  int     `json:"animeId"`
		Episode  int     `json:"episode"`
		InfoHash string  `json:"infoHash"`
		Title    string  `json:"title"`
		Position float64 `json:"position"`
		Playing  bool    `json:"playing"`
		Name     string  `json:"name"`
		Audio    string  `json:"audio"`
		Avatar   string  `json:"avatar"`
	}
	if !decode(w, req, &body) {
		return
	}
	asked := nowMillis()
	if body.AnimeID == 0 || body.Episode <= 0 {
		send(w, http.StatusBadRequest, map[string]any{"error": "Start the episode first."})
		return
	}
	if body.InfoHash == "" {
		send(w, http.StatusBadRequest, map[string]any{"error": "Watch together needs a torrent release, so friends can fetch the same one; this is a file of yours."})
		return
	}
	if !releaseHash.MatchString(body.InfoHash) {
		send(w, http.StatusBadRequest, map[string]any{"error": "That release can't be read. Choose another one."})
		return
	}
	base, homeOnly := "", false
	switch {
	case config.Env("TOGETHER_LOCAL") == "room":
		target, err := s.roomAddress()
		if err != nil {
			s.fail(w, "watch together room port", err)
			return
		}
		base = target
	case config.Env("TOGETHER_LOCAL") != "":
		base = requestOrigin(req)
	case s.tunnel != nil && s.hasBinary("cloudflared"):
		s.togetherMu.Lock()
		s.roomsOpening++
		s.togetherMu.Unlock()
		defer func() {
			s.togetherMu.Lock()
			s.roomsOpening--
			s.togetherMu.Unlock()
		}()
		target, err := s.roomAddress()
		if err != nil {
			s.fail(w, "watch together room port", err)
			return
		}
		s.closeTunnelWhenEmpty()
		url, err := s.tunnel.Open(req.Context(), target)
		if err != nil {
			s.log.Warn("watch together tunnel", "err", err)
			why := "Couldn't open the room to the internet. Check the connection and try again."
			if text := err.Error(); !strings.HasPrefix(text, "cloudflared stopped") && !strings.HasPrefix(text, "start cloudflared") {
				why = "Couldn't open the room to the internet: " + text
			}
			send(w, http.StatusBadGateway, map[string]any{"error": why})
			return
		}
		base = url
	case len(s.httpsNames()) > 0 && s.bound():
		base, homeOnly = fmt.Sprintf("https://%s:%s", s.httpsNames()[0], s.port()), true
		if lan := lanAddrs(); s.certs.HomeBlocked() && len(lan) > 0 {
			base = fmt.Sprintf("http://%s:%s", lan[0], s.port())
		}
	}
	if base == "" {
		send(w, http.StatusConflict, map[string]any{"error": "Hosting a room needs the Watch together download.",
			"needs": "cloudflared"})
		return
	}
	room := &togetherRoom{
		base: base, tunnelled: strings.Contains(base, "trycloudflare.com"),
		code: strings.ToLower(newPairCode()), secret: NewAccessToken(), title: body.Title, created: time.Now(), empty: time.Now(), wait: true,
		state: togetherState{Playing: body.Playing, Position: body.Position, At: asked, AnimeID: body.AnimeID,
			Episode: body.Episode, InfoHash: strings.ToLower(body.InfoHash), Audio: roomAudio(body.Audio)},
	}
	host := &togetherMember{ID: randomHex()[:12], Name: cleanName(body.Name, "Host"), Host: true, Admitted: true,
		token: NewAccessToken()}
	host.picture(body.Avatar)
	room.members, room.owner = []*togetherMember{host}, host.ID
	s.togetherMu.Lock()
	s.expireRooms()
	for s.rooms[room.code] != nil {
		room.code = strings.ToLower(newPairCode())
	}
	s.rooms[room.code] = room
	s.togetherMu.Unlock()
	link := fmt.Sprintf("%s/together/%s?k=%s", base, room.code, room.secret)
	s.log.Info("watch together room opened", "room", room.code, "anime", body.AnimeID, "episode", body.Episode)
	send(w, http.StatusOK, map[string]any{"code": room.code, "link": link, "member": host.ID, "token": host.token,
		"homeOnly": homeOnly})
}

func (s *Server) expireRooms() {
	for code, room := range s.rooms {
		room.mu.Lock()
		gone := room.over()
		room.mu.Unlock()
		if gone {
			delete(s.rooms, code)
		}
	}
}

func (s *Server) roomGuests() int {
	s.togetherMu.Lock()
	defer s.togetherMu.Unlock()
	s.expireRooms()
	guests := 0
	for _, room := range s.rooms {
		room.mu.Lock()
		for _, m := range room.members {
			if !m.Host && m.present() {
				guests++
			}
		}
		room.mu.Unlock()
	}
	return guests
}

func cleanName(name, fallback string) string { return cleanText(name, fallback, 32) }

func cleanTitle(title, fallback string) string { return cleanText(title, fallback, 160) }

func cleanText(name, fallback string, limit int) string {
	name = strings.TrimSpace(strings.Map(func(r rune) rune {
		if r < 32 {
			return -1
		}
		return r
	}, name))
	if utf8.RuneCountInString(name) > limit {
		name = string([]rune(name)[:limit])
	}
	if name == "" {
		return fallback
	}
	return name
}

func uniqueName(members []*togetherMember, name string) string {
	taken := func(n string) bool {
		return slices.ContainsFunc(members, func(m *togetherMember) bool { return strings.EqualFold(m.Name, n) })
	}
	if !taken(name) {
		return name
	}
	for i := 2; ; i++ {
		if n := fmt.Sprintf("%s %d", name, i); !taken(n) {
			return n
		}
	}
}

func (s *Server) togetherInfo(w http.ResponseWriter, req *http.Request) {
	togetherCORS(w)
	room := s.togetherRoom(w, req)
	if room == nil {
		return
	}
	room.mu.Lock()
	defer room.mu.Unlock()
	send(w, http.StatusOK, room.view())
}

func (s *Server) joinTogether(w http.ResponseWriter, req *http.Request) {
	togetherCORS(w)
	room := s.togetherRoom(w, req)
	if room == nil {
		return
	}
	var body struct {
		Name   string `json:"name"`
		Avatar string `json:"avatar"`
	}
	if !decode(w, req, &body) {
		return
	}
	room.mu.Lock()
	defer room.mu.Unlock()
	room.tidy()
	count := func() (in, waiting int) {
		for _, o := range room.members {
			switch {
			case o.Admitted || o.Connected:
				in++
			default:
				waiting++
			}
		}
		return in, waiting
	}
	in, waiting := count()
	if in >= togetherMax {
		room.members = slices.DeleteFunc(room.members, func(m *togetherMember) bool {
			return m.Admitted && !m.Connected && !m.Host && !m.gone.IsZero() && time.Since(m.gone) > fullRoomAway
		})
		in, waiting = count()
	}
	if in >= togetherMax {
		send(w, http.StatusConflict, map[string]any{"error": fmt.Sprintf("The room is full (%d people).", togetherMax)})
		return
	}
	if room.ask && waiting >= togetherKnocks {
		send(w, http.StatusTooManyRequests, map[string]any{"error": "Too many people are waiting to join. Try again in a minute."})
		return
	}
	m := &togetherMember{ID: randomHex()[:12], Name: uniqueName(room.members, cleanName(body.Name, "Friend")), Admitted: !room.ask,
		token: NewAccessToken(), gone: time.Now()}
	m.picture(body.Avatar)
	room.members = append(room.members, m)
	if room.ask {
		if host := room.host(); host != nil {
			room.send(map[string]any{"type": "knock", "member": m.ID, "name": m.Name}, host)
		}
	}
	send(w, http.StatusOK, map[string]any{"member": m.ID, "token": m.token, "admitted": m.Admitted})
}

func (s *Server) enterRoom(w http.ResponseWriter, req *http.Request) (*togetherRoom, *togetherMember) {
	room := s.togetherRoom(w, req)
	if room == nil {
		return nil, nil
	}
	q := req.URL.Query()
	room.mu.Lock()
	defer room.mu.Unlock()
	m := room.member(q.Get("m"), q.Get("t"))
	if m == nil {
		send(w, http.StatusForbidden, map[string]any{"error": "Not in this room."})
		return nil, nil
	}
	return room, m
}

func (s *Server) togetherSocket(w http.ResponseWriter, req *http.Request) {
	room, m := s.enterRoom(w, req)
	if room == nil {
		return
	}
	websocket.Server{
		Handshake: func(*websocket.Config, *http.Request) error { return nil },
		Handler: func(ws *websocket.Conn) {
			defer ws.Close()
			closed := make(chan struct{})
			go func() {
				defer close(closed)
				defer ws.Close()
				var discard string
				for websocket.Message.Receive(ws, &discard) == nil {
					ws.SetReadDeadline(time.Now().Add(roomSilence))
				}
			}()
			heard := -1
			if n, err := strconv.Atoi(req.URL.Query().Get("said")); err == nil {
				heard = n
			}
			followRoom(room, m, heard, closed, func(raw []byte) bool {
				ws.SetWriteDeadline(time.Now().Add(15 * time.Second))
				return websocket.Message.Send(ws, string(raw)) == nil
			})
		},
	}.ServeHTTP(w, req)
}

const togetherStreams = 4

func followRoom(room *togetherRoom, m *togetherMember, heard int, done <-chan struct{}, write func([]byte) bool) {
	room.mu.Lock()
	if !slices.Contains(room.members, m) || len(m.feeds) >= togetherStreams {
		room.mu.Unlock()
		return
	}
	events, pending := make(chan []byte, 256), !m.Admitted
	m.feeds = append(m.feeds, events)
	m.Connected = true
	room.noteEmpty()
	if m.ID == room.owner && !m.Host {
		if host := room.host(); host != nil {
			host.Host = false
		}
		m.Host = true
	}
	if m.Admitted {
		room.sendView()
		if heard >= 0 {
			for _, raw := range room.missed(heard) {
				events <- raw
			}
		}
	}
	if m.Host {
		room.knocksTo(m)
		room.tellLink()
	}
	room.mu.Unlock()

	tick := time.NewTicker(roomTick)
	defer tick.Stop()
	defer func() {
		room.mu.Lock()
		m.feeds = slices.DeleteFunc(m.feeds, func(feed chan []byte) bool { return feed == events })
		if len(m.feeds) == 0 {
			m.Connected, m.Ready, m.gone = false, false, time.Now()
			if room.state.Waiting && room.allReady() {
				room.play(false)
				room.send(map[string]any{"type": "state", "state": room.state})
			}
			room.sendView()
			room.noteEmpty()
		}
		room.mu.Unlock()
	}()
	if pending {
		write([]byte(`{"type":"pending"}`))
	}
	for {
		select {
		case <-done:
			return
		case raw := <-events:
			if !write(raw) {
				return
			}
		case <-tick.C:
			room.mu.Lock()
			over := room.over()
			if !over {
				room.passOn()
			}
			room.mu.Unlock()
			if over || !write(fmt.Appendf(nil, `{"type":"tick","now":%d}`, nowMillis())) {
				return
			}
		}
	}
}

func (s *Server) togetherAct(w http.ResponseWriter, req *http.Request) {
	togetherCORS(w)
	room := s.togetherRoom(w, req)
	if room == nil {
		return
	}
	var body struct {
		Member   string  `json:"member"`
		Token    string  `json:"token"`
		Type     string  `json:"type"`
		Position float64 `json:"position"`
		Ready    bool    `json:"ready"`
		AnimeID  int     `json:"animeId"`
		Episode  int     `json:"episode"`
		InfoHash string  `json:"infoHash"`
		Text     string  `json:"text"`
		Key      string  `json:"key"`
		Title    string  `json:"title"`
		Audio    string  `json:"audio"`
		Pick     int     `json:"pick"`
		Message  int     `json:"message"`
		Reply    int     `json:"reply"`
		Browsing bool    `json:"browsing"`

		Ask    *bool  `json:"ask"`
		Wait   *bool  `json:"wait"`
		Anyone *bool  `json:"anyone"`
		Admit  string `json:"admit"`
		Allow  bool   `json:"allow"`
	}
	if !decode(w, req, &body) {
		return
	}
	room.mu.Lock()
	defer room.mu.Unlock()
	m := room.member(body.Member, body.Token)
	if m == nil || (!m.Admitted && body.Type != "leave") {
		send(w, http.StatusForbidden, map[string]any{"error": "Not in this room."})
		return
	}
	now := nowMillis()
	st := &room.state
	state := func(reason string) {
		room.send(map[string]any{"type": "state", "state": *st, "by": m.Name, "reason": reason, "title": room.title,
			"waitingFor": room.notReady()})
		if room.statuses() != room.shown {
			room.sendView()
		}
	}
	switch body.Type {
	case "play":
		st.Position, st.At = st.at(now), now
		room.play(false)
		state("play")
	case "start":
		if !m.Host {
			send(w, http.StatusForbidden, map[string]any{"error": "Only the room's host can start without everyone."})
			return
		}
		for _, o := range room.members {
			o.skipped = o.skipped || o.awaited()
		}
		room.play(true)
		state("play")
	case "pause":
		st.Playing, st.Waiting, st.Position, st.At = false, false, max(0, body.Position), now
		state("pause")
	case "seek":
		resume := st.Playing || st.Waiting
		st.Position, st.At, st.Playing = max(0, body.Position), now, false
		room.loadAgain()
		st.Waiting = false
		if resume {
			room.play(false)
		}
		state("seek")
	case "ready":
		m.Ready = body.Ready
		if m.Ready {
			m.skipped = false
		}
		switch {
		case st.Waiting && room.allReady():
			room.play(false)
			state("ready")
		case !body.Ready && st.Playing && room.wait && !m.skipped:
			st.Position, st.At, st.Playing, st.Waiting = st.at(now), now, false, true
			state("buffering")
		default:
			room.sendView()
		}
	case "browsing":
		if m.Browsing == body.Browsing {
			break
		}
		m.Browsing = body.Browsing
		if m.Browsing {
			m.Ready = false
		}
		if st.Waiting && room.allReady() {
			room.play(false)
			state("ready")
		} else {
			room.sendView()
		}
	case "episode":
		if body.AnimeID == 0 || body.Episode <= 0 || !releaseHash.MatchString(body.InfoHash) {
			send(w, http.StatusBadRequest, map[string]any{"error": "Which episode?"})
			return
		}
		if !room.canPick(m) {
			send(w, http.StatusForbidden, map[string]any{"error": "Only the host changes what's playing in this room."})
			return
		}
		reason := "episode"
		if body.AnimeID != st.AnimeID {
			reason = "show"
		}
		audio := st.Audio
		if body.Audio != "" {
			audio = roomAudio(body.Audio)
		}
		*st = togetherState{AnimeID: body.AnimeID, Episode: body.Episode, InfoHash: strings.ToLower(body.InfoHash),
			Audio: audio, Position: max(0, body.Position), At: now}
		if title := cleanTitle(body.Title, ""); title != "" {
			room.title = title
		}
		room.loadAgain()
		room.picks = slices.DeleteFunc(room.picks, func(p togetherPick) bool {
			return p.AnimeID == body.AnimeID && p.Episode == body.Episode
		})
		room.play(false)
		room.shown = ""
		state(reason)
	case "release":
		if !room.canPick(m) {
			send(w, http.StatusForbidden, map[string]any{"error": "Only the host changes what's playing in this room."})
			return
		}
		if body.InfoHash != "" && !releaseHash.MatchString(body.InfoHash) {
			send(w, http.StatusBadRequest, map[string]any{"error": "That release can't be read. Choose another one."})
			return
		}
		if body.AnimeID == st.AnimeID && body.Episode == st.Episode && body.InfoHash != "" {
			st.InfoHash = strings.ToLower(body.InfoHash)
			room.sendView()
		}
	case "audio":
		if !room.canPick(m) {
			send(w, http.StatusForbidden, map[string]any{"error": "Only the host picks the audio in this room."})
			return
		}
		if next := roomAudio(body.Audio); next != st.Audio {
			st.Position, st.At = st.at(now), now
			st.Audio = next
			room.loadAgain()
			state("audio")
		}
	case "suggest":
		if body.AnimeID == 0 || body.Episode <= 0 {
			send(w, http.StatusBadRequest, map[string]any{"error": "Which episode?"})
			return
		}
		if body.AnimeID == st.AnimeID && body.Episode == st.Episode {
			send(w, http.StatusConflict, map[string]any{"error": "The room is already watching this."})
			return
		}
		room.picks = slices.DeleteFunc(room.picks, func(p togetherPick) bool {
			return p.Member == m.ID || p.AnimeID == body.AnimeID && p.Episode == body.Episode
		})
		room.picked++
		pick := togetherPick{ID: room.picked, Member: m.ID, By: m.Name, AnimeID: body.AnimeID, Episode: body.Episode,
			Title: cleanTitle(body.Title, "Another show")}
		room.picks = append(room.picks, pick)
		if len(room.picks) > togetherPicks {
			room.picks = room.picks[len(room.picks)-togetherPicks:]
		}
		room.send(map[string]any{"type": "suggest", "pick": pick})
		room.sendView()
	case "unsuggest":
		before := len(room.picks)
		room.picks = slices.DeleteFunc(room.picks, func(p togetherPick) bool {
			return p.ID == body.Pick && (m.Host || p.Member == m.ID)
		})
		if len(room.picks) != before {
			room.sendView()
		}
	case "chat", "react":
		text := strings.TrimSpace(body.Text)
		if body.Type == "react" && !slices.Contains(togetherReactions, text) || text == "" {
			send(w, http.StatusBadRequest, map[string]any{"error": "Nothing to send."})
			return
		}
		if utf8.RuneCountInString(text) > 500 {
			text = string([]rune(text)[:500])
		}
		if len(body.Key) > 64 {
			body.Key = ""
		}
		if body.Key != "" && slices.ContainsFunc(room.chats, func(c togetherChat) bool { return c.Member == m.ID && c.Key == body.Key }) {
			break
		}
		room.said++
		chat := togetherChat{ID: room.said, From: m.Name, Member: m.ID, Text: text, Key: body.Key, Quick: body.Type == "react"}
		if i := slices.IndexFunc(room.chats, func(c togetherChat) bool { return c.ID == body.Reply }); i >= 0 {
			chat.Reply = room.chats[i].quote()
		}
		room.keepChat(chat)
		room.send(chat.event())
	case "reaction":
		emoji := strings.TrimSpace(body.Text)
		if !reactionEmoji(emoji) {
			send(w, http.StatusBadRequest, map[string]any{"error": "Pick an emoji."})
			return
		}
		i := slices.IndexFunc(room.chats, func(c togetherChat) bool { return c.ID == body.Message })
		if i < 0 {
			send(w, http.StatusNotFound, map[string]any{"error": "That message is too old to react to."})
			return
		}
		chat := &room.chats[i]
		if !chat.toggle(emoji, m) {
			send(w, http.StatusConflict, map[string]any{"error": "That message has all the reactions it can take."})
			return
		}
		reacts := chat.Reacts
		if reacts == nil {
			reacts = []togetherReact{}
		}
		room.send(map[string]any{"type": "reacts", "id": chat.ID, "reacts": reacts})
	case "settings", "admit":
		if !m.Host {
			send(w, http.StatusForbidden, map[string]any{"error": "Only the room's host can change that."})
			return
		}
		if body.Ask != nil {
			room.ask = *body.Ask
			if !room.ask {
				for _, o := range room.members {
					if !o.Admitted {
						o.Admitted = true
						room.send(map[string]any{"type": "admitted"}, o)
					}
				}
			}
		}
		if body.Wait != nil {
			room.wait = *body.Wait
			if !room.wait && st.Waiting {
				room.play(false)
			}
		}
		if body.Anyone != nil {
			room.anyone = *body.Anyone
		}
		if body.Admit != "" {
			for i, o := range room.members {
				if o.ID != body.Admit || o.Admitted {
					continue
				}
				if body.Allow {
					o.Admitted = true
					room.send(map[string]any{"type": "admitted"}, o)
				} else {
					room.send(map[string]any{"type": "refused"}, o)
					room.members = slices.Delete(room.members, i, i+1)
				}
				break
			}
		}
		room.noteEmpty()
		room.sendView()
	case "leave":
		room.members = slices.DeleteFunc(room.members, func(o *togetherMember) bool { return o == m })
		room.unknock(m)
		room.tidy()
		room.ended = room.host() == nil
		room.sendView()
	default:
		send(w, http.StatusBadRequest, map[string]any{"error": "Unknown action."})
		return
	}
	send(w, http.StatusOK, map[string]any{"ok": true})
}

func (s *Server) togetherPage(w http.ResponseWriter, req *http.Request) {
	link := "https://" + req.Host + req.URL.RequestURI()
	if req.TLS == nil && !relayed(req) {
		link = "http://" + req.Host + req.URL.RequestURI()
	}
	w.Header().Set("Content-Type", "text/html; charset=utf-8")
	w.Header().Set("Cache-Control", "no-store")
	fmt.Fprint(w, `<!doctype html><html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1"><meta name="theme-color" content="#0b0c10">
<title>Watch together on Yoru</title><style>
html{scrollbar-width:thin;scrollbar-color:#1e212a #0b0c10}
body{margin:0;min-height:100vh;display:grid;place-items:center;background:#0b0c10;color:#d6dbe6;font:18px/1.5 system-ui,sans-serif}
main{max-width:32rem;padding:2rem;text-align:center}h1{font-size:1.5rem;margin:0 0 .75rem}p{margin:0 0 1rem;color:#8b93a7}
code{display:block;margin:1rem 0;padding:.75rem;border-radius:.6rem;background:#161a23;color:#fff;font-size:.8rem;word-break:break-all}
button,a.open{display:inline-block;font:inherit;font-weight:600;padding:.6rem 1.2rem;border:0;border-radius:.6rem;background:#5865f2;color:#fff;cursor:pointer;text-decoration:none;min-height:1.5rem}
button.quiet{background:#1e212a;color:#d6dbe6}.row{display:flex;gap:.6rem;justify-content:center;flex-wrap:wrap}small{display:block;margin-top:1rem;color:#6b7386;font-size:.85rem}
.touch{display:none}@media (hover:none) and (pointer:coarse){.computer{display:none!important}.touch{display:block}button.quiet{background:#5865f2;color:#fff;min-height:44px}}
</style></head><body><main><h1>Watch together on Yoru</h1>
<p class="computer">Yoru running on this computer opens the room in one step. It fetches the episode itself and joins.</p>
<p class="touch">Copy the link, open Yoru and paste it into its search.</p>
<div class="row"><a class="open computer" href="http://localhost:4321/open?url=`+url.QueryEscape(link)+`">Open in my Yoru</a>
<button class="quiet" onclick="copyLink(this)">Copy link</button></div>
<code id="link">`+html.EscapeString(link)+`</code>
<small class="computer">Or paste the link into Yoru's search.</small>
<small class="touch">On Android you can also use Share, then Yoru.</small>
</main><script>function copyLink(button){const link=document.getElementById('link');
const copied=()=>{button.textContent='Copied'};
const older=()=>{getSelection().selectAllChildren(link);if(document.execCommand('copy'))copied()};
if(navigator.clipboard)navigator.clipboard.writeText(link.textContent).then(copied,older);else older()}</script></body></html>`)
}

func (s *Server) tunnelledRooms() []*togetherRoom {
	s.togetherMu.Lock()
	defer s.togetherMu.Unlock()
	s.expireRooms()
	var rooms []*togetherRoom
	for _, r := range s.rooms {
		if r.tunnelled {
			rooms = append(rooms, r)
		}
	}
	return rooms
}

func (s *Server) reopenTunnel() {
	if s.tunnel != nil {
		s.reopenRooms(s.tunnel.Open)
	}
}

func (s *Server) reopenRooms(open func(context.Context, string) (string, error)) {
	s.reopenMu.Lock()
	defer s.reopenMu.Unlock()
	attempt := func() (string, error) {
		target, err := s.roomAddress()
		if err != nil {
			return "", err
		}
		ctx, cancel := context.WithTimeout(context.Background(), 2*time.Minute)
		defer cancel()
		return open(ctx, target)
	}
	for wait := reopenWait; len(s.tunnelledRooms()) > 0; wait = min(wait*2, time.Minute) {
		base, err := attempt()
		if errors.Is(err, tunnel.ErrStopping) {
			return
		}
		if err != nil {
			s.log.Warn("reopen the watch together tunnel", "err", err, "again", wait)
			time.Sleep(wait)
			continue
		}
		s.log.Info("watch together tunnel reopened", "url", base)
		for _, r := range s.tunnelledRooms() {
			r.mu.Lock()
			if r.base != base {
				r.base, r.link = base, fmt.Sprintf("%s/together/%s?k=%s", base, r.code, r.secret)
				r.tellLink()
			}
			r.mu.Unlock()
		}
		return
	}
}
