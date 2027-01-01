package server

import (
	"cmp"
	"context"
	"encoding/json"
	"errors"
	"math"
	"net"
	"net/http"
	"net/url"
	"path/filepath"
	"strings"
	"sync"
	"time"

	"yoru/internal/tv"
)

var tvSavesEvery = 10 * time.Second

const (
	hlsType = "application/vnd.apple.mpegurl"
	tvAsks  = 12 * time.Second
)

var errTVGone = errors.New("Yoru can't find this TV any more. Check that it's on and on the same network.")

type tvSet struct {
	mu   sync.Mutex
	seen map[string]tv.Device
	on   map[string]*tvPlay
	find func(context.Context) []tv.Device
	play func(tv.Device, []tv.Item, json.RawMessage) tv.Remote
	home func() (net.IP, bool)
}

type tvAsk struct {
	AnimeID int      `json:"animeId"`
	Episode int      `json:"episode"`
	From    *float64 `json:"at"`
	Sub     string   `json:"sub"`
	Look    string   `json:"look"`
	Scale   float64  `json:"scale"`
	Next    bool     `json:"next"`

	at float64
}

type tvPlay struct {
	device tv.Device
	held   grant
	host   bool
	ctx    context.Context
	cancel context.CancelFunc

	mu     sync.Mutex
	remote tv.Remote
	last   tv.State
	more   bool
}

type tvShown struct {
	ID       string   `json:"id"`
	Name     string   `json:"name"`
	Model    string   `json:"model,omitempty"`
	Kind     tv.Kind  `json:"kind"`
	Phase    tv.Phase `json:"phase,omitempty"`
	AnimeID  int      `json:"animeId,omitempty"`
	Episode  int      `json:"episode,omitempty"`
	Title    string   `json:"title,omitempty"`
	At       float64  `json:"at"`
	Length   float64  `json:"length"`
	Volume   float64  `json:"volume"`
	Problem  string   `json:"problem,omitempty"`
	Original bool     `json:"original,omitempty"`
}

func (t *tvSet) look(ctx context.Context) []tv.Device {
	found := t.find(ctx)
	t.mu.Lock()
	defer t.mu.Unlock()
	if t.seen == nil {
		t.seen = map[string]tv.Device{}
	}
	listed := map[string]bool{}
	for _, device := range found {
		t.seen[device.ID], listed[device.ID] = device, true
	}
	for id, play := range t.on {
		if !listed[id] && !play.state().Phase.Over() {
			found = append(found, play.device)
		}
	}
	return found
}

func (t *tvSet) device(ctx context.Context, id string) (tv.Device, bool) {
	t.mu.Lock()
	device, known := t.seen[id]
	t.mu.Unlock()
	if known {
		return device, true
	}
	t.look(ctx)
	t.mu.Lock()
	defer t.mu.Unlock()
	device, known = t.seen[id]
	return device, known
}

func (t *tvSet) playing(id string) *tvPlay {
	t.mu.Lock()
	defer t.mu.Unlock()
	return t.on[id]
}

func (t *tvSet) put(play *tvPlay) {
	t.mu.Lock()
	if t.on == nil {
		t.on = map[string]*tvPlay{}
	}
	before := t.on[play.device.ID]
	t.on[play.device.ID] = play
	t.mu.Unlock()
	if before != nil {
		before.leave()
	}
}

func (p *tvPlay) state() tv.State {
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.remote == nil {
		return p.last
	}
	state := p.remote.State()
	if state.Phase == tv.Ended && p.more {
		state.Phase = tv.Loading
	}
	return state
}

func (p *tvPlay) set(change func()) {
	p.mu.Lock()
	defer p.mu.Unlock()
	change()
}

func (p *tvPlay) now() tv.Remote {
	p.mu.Lock()
	defer p.mu.Unlock()
	return p.remote
}

func (p *tvPlay) leave() {
	p.cancel()
	if remote := p.now(); remote != nil {
		remote.Leave()
	}
}

func (p *tvPlay) fail(err error) {
	p.set(func() {
		p.remote, p.last.Phase, p.last.Problem = nil, tv.Failed, err.Error()
		if p.ctx.Err() != nil {
			p.last.Phase, p.last.Problem = tv.Left, ""
		}
	})
}

func (s *Server) tvReached(w http.ResponseWriter, r *http.Request) bool {
	if awayFromHome(clientAddr(r)) {
		send(w, http.StatusForbidden, map[string]any{"error": "A TV can be used only from the same network as Yoru."})
		return false
	}
	return true
}

func (s *Server) reachable() bool { return s.rebind == nil || s.bound() }

func (s *Server) shownTV(ctx context.Context, device tv.Device) tvShown {
	out := tvShown{ID: device.ID, Name: device.Name, Model: device.Model, Kind: device.Kind, Volume: -1,
		Original: device.Kind == tv.DLNA}
	play := s.tvs.playing(device.ID)
	if play == nil {
		return out
	}
	state := play.state()
	out.Phase, out.At, out.Length, out.Volume, out.Problem = state.Phase, state.At, state.Length, state.Volume, state.Problem
	if animeID, episode, ok := parseSessionID(state.Key); ok {
		out.AnimeID, out.Episode, out.Title = animeID, episode, s.store.ShownTitle(ctx, animeID)
	}
	return out
}

func (s *Server) listTVs(w http.ResponseWriter, r *http.Request) {
	if !s.tvReached(w, r) {
		return
	}
	shown := []tvShown{}
	if s.reachable() {
		for _, device := range s.tvs.look(r.Context()) {
			shown = append(shown, s.shownTV(r.Context(), device))
		}
	}
	send(w, http.StatusOK, map[string]any{"reachable": s.reachable(), "tvs": shown})
}

func (s *Server) tellAirPlay(w http.ResponseWriter, r *http.Request) {
	var told tv.Told
	if !decode(w, r, &told) {
		return
	}
	play := s.tvs.playing(tv.AirPlayID)
	if play == nil {
		send(w, http.StatusOK, tv.Orders{Over: true})
		return
	}
	if page, ok := play.now().(*tv.Page); ok {
		send(w, http.StatusOK, page.Tell(told))
		return
	}
	send(w, http.StatusOK, tv.Orders{Over: play.state().Phase.Over()})
}

func (s *Server) tvNow(w http.ResponseWriter, r *http.Request) {
	if !s.tvReached(w, r) {
		return
	}
	play := s.tvs.playing(r.PathValue("tv"))
	if play == nil {
		send(w, http.StatusNotFound, map[string]any{"error": "Nothing plays on this TV."})
		return
	}
	send(w, http.StatusOK, s.shownTV(r.Context(), play.device))
}

func (s *Server) playOnTV(w http.ResponseWriter, r *http.Request) {
	var ask tvAsk
	if !s.tvReached(w, r) || !decode(w, r, &ask) {
		return
	}
	if ask.AnimeID == 0 || ask.Episode <= 0 {
		send(w, http.StatusBadRequest, map[string]any{"error": "animeId and episode are required"})
		return
	}
	if ask.From != nil {
		ask.at = max(0, *ask.From)
	} else if at, err := s.store.ResumeAt(r.Context(), ask.AnimeID, epKey(ask.Episode)); err == nil {
		ask.at = at
	}
	if !s.reachable() {
		send(w, http.StatusConflict, map[string]any{"error": "TVs can't reach Yoru yet. Turn on access from other devices."})
		return
	}
	if s.streams == nil || s.playback == nil {
		send(w, http.StatusServiceUnavailable, map[string]any{"error": "Yoru can't play right now."})
		return
	}
	device, known := tv.Mac(), fromHost(r)
	if id := r.PathValue("tv"); id != tv.AirPlayID {
		device, known = s.tvs.device(r.Context(), id)
	}
	if !known {
		send(w, http.StatusNotFound, map[string]any{"error": errTVGone.Error()})
		return
	}
	ctx, cancel := context.WithCancel(context.Background())
	play := &tvPlay{device: device, held: s.newGrant(r, "", time.Now().Add(externalFor)), host: fromHost(r), ctx: ctx, cancel: cancel,
		last: tv.State{Phase: tv.Connecting, Key: sessionID(ask.AnimeID, ask.Episode), At: ask.at, Volume: -1}}
	s.tvs.put(play)
	go s.runTV(play, ask)
	send(w, http.StatusOK, s.shownTV(r.Context(), device))
}

func (s *Server) driveTV(w http.ResponseWriter, r *http.Request) {
	var body struct {
		What string  `json:"what"`
		To   float64 `json:"to"`
	}
	if !s.tvReached(w, r) || !decode(w, r, &body) {
		return
	}
	play := s.tvs.playing(r.PathValue("tv"))
	if play == nil {
		send(w, http.StatusNotFound, map[string]any{"error": "Nothing plays on this TV."})
		return
	}
	if err := play.do(r.Context(), body.What, body.To); err != nil {
		s.log.Info("the TV didn't do it", "tv", play.device.Name, "what", body.What, "err", err)
		send(w, http.StatusConflict, map[string]any{"error": "The TV didn't answer. Try again."})
		return
	}
	send(w, http.StatusOK, s.shownTV(r.Context(), play.device))
}

func (p *tvPlay) do(ctx context.Context, what string, to float64) error {
	ctx, cancel := context.WithTimeout(ctx, tvAsks)
	defer cancel()
	remote := p.now()
	if what == "stop" {
		p.cancel()
		if remote != nil {
			return remote.Stop(ctx)
		}
		p.set(func() { p.last.Phase = tv.Left })
		return nil
	}
	if remote == nil {
		return errors.New("the episode is still opening")
	}
	switch what {
	case "play", "pause":
		return remote.SetPlaying(ctx, what == "play")
	case "seek":
		to = max(0, to)
		if length := remote.State().Length; length > 0 {
			to = min(to, length)
		}
		return remote.Seek(ctx, to)
	case "volume":
		return remote.SetVolume(ctx, min(max(0, to), 1))
	}
	return errors.New("unknown command " + what)
}

func (s *Server) runTV(play *tvPlay, ask tvAsk) {
	defer play.cancel()
	var rest []string
	if ask.Next && play.device.Kind == tv.DLNA {
		for _, item := range s.castQueue(play.ctx, ask.AnimeID, ask.Episode, "", play.held, "", "") {
			rest = append(rest, item.Key)
		}
	}
	for {
		items, err := s.tvItems(play, ask)
		if err != nil {
			s.log.Warn("play on the TV", "tv", play.device.Name, "anime", ask.AnimeID, "episode", ask.Episode, "err", err)
			play.fail(err)
			return
		}
		remote := s.tvs.play(play.device, items, castStyle(ask.Look, ask.Scale))
		play.set(func() { play.remote, play.more = remote, len(rest) > 0 })
		if play.ctx.Err() != nil {
			remote.Leave()
			return
		}
		s.log.Info("playing on the TV", "tv", play.device.Name, "kind", play.device.Kind, "anime", ask.AnimeID, "episode", ask.Episode)
		end := s.followTV(play, remote)
		if end != tv.Ended || len(rest) == 0 || play.ctx.Err() != nil {
			return
		}
		ask.AnimeID, ask.Episode, _ = parseSessionID(rest[0])
		ask.at = 0
		play.set(func() {
			play.last = tv.State{Phase: tv.Connecting, Key: rest[0], Volume: remote.State().Volume}
			play.remote = nil
		})
		rest = rest[1:]
	}
}

func (s *Server) tvItems(play *tvPlay, ask tvAsk) ([]tv.Item, error) {
	base, err := s.seenByTV(play.device)
	if err != nil {
		return nil, err
	}
	if play.device.Kind == tv.DLNA {
		return s.originalItem(play, ask, base)
	}
	if _, err := s.queuedSession(play.ctx, ask.AnimeID, ask.Episode, ask.Sub, ""); err != nil {
		return nil, err
	}
	episodes := []queuedCast{s.castEpisode(play.ctx, ask.AnimeID, ask.Episode, base, play.held, ask.Sub, "")}
	if ask.Next {
		episodes = append(episodes, s.castQueue(play.ctx, ask.AnimeID, ask.Episode, base, play.held, ask.Sub, "")...)
	}
	items := make([]tv.Item, len(episodes))
	for i, one := range episodes {
		items[i] = tv.Item{Key: one.Key, URL: one.URL, Type: hlsType, Title: one.Title, Subtitle: one.Subtitle, Artwork: one.Artwork}
		if play.device.Kind == tv.AirPlay {
			items[i].URL = strings.TrimSuffix(one.URL, "playlist.m3u8") + "master.m3u8"
		}
		if len(one.Subtitles) > 0 {
			items[i].Track = &tv.Track{URL: one.Subtitles[0].URL, Language: one.Subtitles[0].Language}
		}
	}
	items[0].At = ask.at
	return items, nil
}

func (s *Server) originalItem(play *tvPlay, ask tvAsk, base string) ([]tv.Item, error) {
	var started struct {
		StreamURL string `json:"streamUrl"`
	}
	ctx, cancel := context.WithTimeout(play.ctx, 5*time.Minute)
	defer cancel()
	if err := within(ctx, s.play, http.MethodPost, "/api/play", map[string]any{"animeId": ask.AnimeID, "episode": ask.Episode},
		&started); err != nil {
		return nil, err
	}
	name, err := s.sourceName(ctx, started.StreamURL)
	if err != nil {
		return nil, err
	}
	held := play.held
	held.Source = started.StreamURL
	about := s.castEpisode(ctx, ask.AnimeID, ask.Episode, base, play.held, "", "")
	return []tv.Item{{Key: about.Key, URL: base + "/x/" + s.signGrant(held) + "/" + url.PathEscape(name), Type: videoType(name),
		Title: about.Title, Subtitle: about.Subtitle, Artwork: about.Artwork, At: ask.at}}, nil
}

func videoType(name string) string {
	types := map[string]string{".mkv": "video/x-matroska", ".mp4": "video/mp4", ".m4v": "video/mp4", ".webm": "video/webm",
		".avi": "video/x-msvideo", ".ts": "video/mp2t", ".m2ts": "video/mp2t", ".mov": "video/quicktime", ".wmv": "video/x-ms-wmv"}
	return cmp.Or(types[strings.ToLower(filepath.Ext(name))], "video/x-matroska")
}

func (s *Server) seenByTV(device tv.Device) (string, error) {
	if device.Kind == tv.AirPlay {
		home, ok := s.tvs.home()
		if !ok {
			return "", errors.New("This Mac isn't on a home network, so a TV can't reach it.")
		}
		return "http://" + net.JoinHostPort(home.String(), s.port()), nil
	}
	host, _, err := net.SplitHostPort(device.Address)
	if err != nil {
		host = device.Address
	}
	conn, err := net.Dial("udp", net.JoinHostPort(host, "9"))
	if err != nil {
		return "", errTVGone
	}
	defer conn.Close()
	here, _, err := net.SplitHostPort(conn.LocalAddr().String())
	if err != nil {
		return "", errTVGone
	}
	return "http://" + net.JoinHostPort(here, s.port()), nil
}

type tvMark struct {
	tv.State
	saved time.Time
}

func (s *Server) followTV(play *tvPlay, remote tv.Remote) tv.Phase {
	mark := tvMark{State: remote.State(), saved: time.Now()}
	began := mark.Key
	tick := time.NewTicker(tvSavesEvery)
	defer tick.Stop()
	for {
		over := false
		select {
		case <-remote.Done():
			over = true
		case <-tick.C:
		}
		now := remote.State()
		if now.Key != mark.Key {
			done := mark.State
			done.At, done.Phase = done.Length, tv.Ended
			s.saveTV(play, &mark, done)
			if s.streams != nil {
				s.streams.TVLeft(mark.Key)
			}
			mark = tvMark{State: tv.State{Key: now.Key}, saved: time.Now()}
		}
		if now.Phase == tv.Ended {
			now.At = now.Length
		}
		s.saveTV(play, &mark, now)
		if over {
			if s.streams != nil {
				s.streams.TVLeft(now.Key)
				s.streams.TVLeft(began)
			}
			s.log.Info("the TV is done", "tv", play.device.Name, "how", now.Phase, "problem", now.Problem)
			return now.Phase
		}
	}
}

func (s *Server) saveTV(play *tvPlay, mark *tvMark, now tv.State) {
	animeID, episode, ok := parseSessionID(now.Key)
	if !ok {
		return
	}
	when := time.Now()
	s.tvMu.Lock()
	s.pageReported[now.Key], s.pageOn[now.Key] = when, when
	if now.Phase.Over() {
		delete(s.pageOn, now.Key)
	}
	s.tvMu.Unlock()
	if now.Length <= 0 {
		return
	}
	ctx, cancel := detached(30 * time.Second)
	defer cancel()
	s.presence.Report(ctx, animeID, episode, now.At, now.Length, now.Phase == tv.Paused, now.Phase.Over(), play.host)
	if now.At == mark.At {
		mark.saved, mark.State = when, now
		return
	}
	played := min(max(0, now.At-mark.At), when.Sub(mark.saved).Seconds())
	if _, err := s.savePosition(ctx, animeID, episode, now.At, now.Length, played); err != nil {
		s.log.Warn("save the TV's progress", "anime", animeID, "episode", episode, "err", err)
		return
	}
	mark.saved, mark.State = when, now
	if !now.Phase.Over() {
		s.maybeReadyNext(ctx, animeID, episode, now.At, now.Length)
	}
}

func castStyle(look string, scale float64) json.RawMessage {
	style := map[string]any{"fontScale": math.Round(cmp.Or(scale, 1)*100) / 100}
	colour := "#FFFFFFFF"
	if strings.HasPrefix(look, "yellow") {
		colour = "#FFFF00FF"
	}
	switch look {
	case "outline", "yellow":
		style["edgeType"], style["edgeColor"], style["backgroundColor"] = "OUTLINE", "#000000FF", "#00000000"
		style["foregroundColor"] = colour
	case "box", "yellow-box":
		style["edgeType"], style["backgroundColor"], style["foregroundColor"] = "NONE", "#0000009F", colour
	}
	raw, _ := json.Marshal(style)
	return raw
}
