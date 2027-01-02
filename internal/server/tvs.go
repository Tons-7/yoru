package server

import (
	"cmp"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"math"
	"net"
	"net/http"
	"net/url"
	"path/filepath"
	"runtime"
	"strings"
	"sync"
	"time"

	"yoru/internal/store"
	"yoru/internal/transcode"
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
	grow func(ctx context.Context, key, sub string) bool

	files map[string]store.TorrentRecord
	holds int
}

type tvAsk struct {
	AnimeID int      `json:"animeId"`
	Episode int      `json:"episode"`
	From    *float64 `json:"at"`
	Length  float64  `json:"length"`
	Sub     string   `json:"sub"`
	Track   *int     `json:"track"`
	Sound   *int     `json:"sound"`
	Delay   float64  `json:"delay"`
	Look    string   `json:"look"`
	Scale   float64  `json:"scale"`
	Next    bool     `json:"next"`

	at float64
}

func (a tvAsk) pick() string {
	return tvPick{Lang: a.Sub, Track: a.Track, Sound: a.Sound, Delay: a.Delay}.String()
}

type tvPlay struct {
	device tv.Device
	held   grant
	host   bool
	ctx    context.Context
	cancel context.CancelFunc

	mu       sync.Mutex
	remote   tv.Remote
	before   *tvPlay
	replaced bool
	last     tv.State
	more     bool
	growing  string
	checked  string
	tracks   map[string]string
	picks    map[string]string
	free     func()
	source   string
}

func (p *tvPlay) whole(ctx context.Context, s *Server) bool {
	source, key := "", ""
	p.set(func() { source, key = p.source, p.last.Key })
	animeID, episode, ok := parseSessionID(key)
	if !ok || source == "" {
		return false
	}
	if !isTorrentSource(source) {
		return true
	}
	rec, found, err := s.torrentBehind(ctx, animeID, episode, source)
	return err == nil && found && s.torrentWhole(ctx, rec)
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
	Cannot   string   `json:"cannot,omitempty"`
	Original bool     `json:"original,omitempty"`
	Growing  bool     `json:"growing,omitempty"`

	Sounds []transcode.Stream `json:"sounds,omitempty"`
	Words  []transcode.Stream `json:"words,omitempty"`
	Sound  *int               `json:"sound,omitempty"`
	Word   *int               `json:"word,omitempty"`
	Delay  float64            `json:"delay,omitempty"`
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

func (t *tvSet) forget(id string) {
	t.mu.Lock()
	defer t.mu.Unlock()
	delete(t.seen, id)
}

func (t *tvSet) playing(id string) *tvPlay {
	t.mu.Lock()
	defer t.mu.Unlock()
	return t.on[id]
}

func (t *tvSet) put(play *tvPlay) {
	t.mu.Lock()
	defer t.mu.Unlock()
	if t.on == nil {
		t.on = map[string]*tvPlay{}
	}
	if old := t.on[play.device.ID]; old != nil {
		play.before = old.handOver()
	}
	t.on[play.device.ID] = play
}

func (p *tvPlay) handOver() *tvPlay {
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.remote != nil && !p.remote.State().Phase.Over() {
		p.replaced = true
		return p
	}
	p.cancel()
	before := p.before
	p.before = nil
	return before
}

func (p *tvPlay) start(begin func() tv.Remote) tv.Remote {
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.ctx.Err() != nil {
		return nil
	}
	if p.before != nil {
		p.before.leave()
		p.before = nil
	}
	p.remote = begin()
	return p.remote
}

func (p *tvPlay) end() tv.Remote {
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.remote == nil {
		p.cancel()
		p.before, p.last.Phase = nil, tv.Left
	}
	return p.remote
}

func (p *tvPlay) stillOn() *tvPlay {
	p.mu.Lock()
	defer p.mu.Unlock()
	return p.before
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
	if before := p.stillOn(); before != nil {
		before.leave()
	}
	if remote := p.now(); remote != nil {
		remote.Leave()
	}
}

func (p *tvPlay) fail(err error) {
	var before *tvPlay
	p.set(func() {
		before, p.before = p.before, nil
		p.remote, p.last.Phase, p.last.Problem = nil, tv.Failed, err.Error()
		if p.ctx.Err() != nil {
			p.last.Phase, p.last.Problem = tv.Left, ""
		}
	})
	if before != nil && before.do(context.Background(), "stop", 0) != nil {
		before.leave()
	}
}

func (s *Server) tvReached(w http.ResponseWriter, r *http.Request) bool {
	if awayFromHome(clientAddr(r)) {
		send(w, http.StatusForbidden, map[string]any{"error": "A TV can be used only from the same network as Yoru."})
		return false
	}
	return true
}

func (s *Server) reachable() bool { return s.rebind == nil || s.bound() }

func (s *Server) converts() bool { return s.streams != nil && s.streams.Installed() }

func (s *Server) cannotReach(device tv.Device) string {
	switch {
	case device.Kind == tv.DLNA || s.converts():
		return ""
	case runtime.GOOS == "android":
		return "This TV needs Yoru on a computer."
	}
	return "This TV needs ffmpeg, which isn't installed on Yoru's computer yet."
}

func (p *tvPlay) letGo() {
	p.mu.Lock()
	free := p.free
	p.free = nil
	p.mu.Unlock()
	if free != nil {
		free()
	}
}

func (s *Server) fileOnTV(id string) (store.TorrentRecord, bool) {
	s.tvs.mu.Lock()
	defer s.tvs.mu.Unlock()
	rec, ok := s.tvs.files[id]
	return rec, ok
}

func (s *Server) holdForTV(ctx context.Context, animeID, episode int, source string) (free func()) {
	left := func() { s.leaveLater(animeID, episode) }
	if !isTorrentSource(source) {
		return func() {}
	}
	rec, found, err := s.torrentBehind(ctx, animeID, episode, source)
	if err != nil || !found {
		return left
	}
	if s.streaming(animeID, episode) || s.playback.InWindow(animeID, episode) {
		err = s.store.PinBeside(ctx, rec.InfoHash, rec.FileIndex)
	} else {
		err = s.store.PinPlaying(ctx, animeID, epKey(episode), rec.InfoHash, rec.FileIndex)
	}
	if err != nil {
		s.log.Warn("pin the episode on the TV", "anime", animeID, "episode", episode, "err", err)
	}
	prefs, err := s.store.Prefs(ctx, 0)
	if s.torrentWhole(ctx, rec) || err == nil && prefs.String("downloads.while_watching") == "continue" {
		return left
	}
	s.tvs.mu.Lock()
	s.tvs.holds++
	id := fmt.Sprintf("%s-tv%d", sessionID(animeID, episode), s.tvs.holds)
	if s.tvs.files == nil {
		s.tvs.files = map[string]store.TorrentRecord{}
	}
	s.tvs.files[id] = rec
	s.tvs.mu.Unlock()
	s.downloader.Hold(id)
	if !s.downloader.LetsOthersGoOn(id) {
		s.playback.Yield(ctx, animeID, episode)
	}
	return func() {
		s.tvs.mu.Lock()
		delete(s.tvs.files, id)
		s.tvs.mu.Unlock()
		s.downloader.Release(id)
		left()
	}
}

func (s *Server) shownTV(ctx context.Context, device tv.Device) tvShown {
	out := tvShown{ID: device.ID, Name: device.Name, Model: device.Model, Kind: device.Kind, Volume: -1,
		Original: device.Kind == tv.DLNA, Cannot: s.cannotReach(device)}
	play := s.tvs.playing(device.ID)
	if play == nil {
		return out
	}
	state := play.state()
	out.Phase, out.At, out.Length, out.Volume, out.Problem = state.Phase, state.At, state.Length, state.Volume, state.Problem
	if animeID, episode, ok := parseSessionID(state.Key); ok {
		out.AnimeID, out.Episode, out.Title = animeID, episode, s.store.ShownTitle(ctx, animeID)
	}
	picked, lang := false, ""
	play.set(func() {
		out.Growing = play.growing != "" && play.growing == state.Key
		lang, picked = play.picks[state.Key]
	})
	if picked && !state.Phase.Over() {
		s.showTracks(ctx, &out, lang)
	}
	return out
}

func (s *Server) showTracks(ctx context.Context, out *tvShown, lang string) {
	session := s.openedForTV(sessionID(out.AnimeID, out.Episode), lang)
	if session == nil || session.Info == nil {
		return
	}
	out.Sounds = session.Info.Audio
	if at := session.AudioTrack(); at < len(out.Sounds) {
		out.Sound = &out.Sounds[at].Index
	}
	text := textTracks(session)
	out.Words, out.Delay = append(text, pictureTracks(session)...), readTVPick(lang).Delay
	track, found := readTVPick(lang).in(out.Words)
	if !found {
		track, found = s.tvTrack(ctx, session, text, out.AnimeID, lang)
	}
	if !found {
		track, found = s.tvTrack(ctx, session, pictureTracks(session), out.AnimeID, lang)
	}
	if found {
		out.Word = &track
	}
}

func (s *Server) openedForTV(key, lang string) *transcode.Session {
	animeID, episode, ok := parseSessionID(key)
	if !ok || s.streams == nil {
		return nil
	}
	s.tvMu.Lock()
	opened := s.tvOpens[tvKey(animeID, episode, lang, "")]
	s.tvMu.Unlock()
	if opened == nil {
		return nil
	}
	select {
	case <-opened.done:
	default:
		return nil
	}
	session, live := s.streams.Get(opened.id)
	if !live {
		return nil
	}
	return session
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
	if before := play.stillOn(); before != nil {
		if page, ok := before.now().(*tv.Page); ok {
			orders := page.Tell(told)
			orders.Over = false
			if told.Key != orders.Key {
				orders.URL = ""
			}
			send(w, http.StatusOK, orders)
			return
		}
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
	if cannot := s.cannotReach(device); cannot != "" {
		send(w, http.StatusConflict, map[string]any{"error": cannot})
		return
	}
	ask.Sub, _, _ = strings.Cut(ask.Sub, "~")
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
	if what == "stop" {
		if before := p.stillOn(); before != nil {
			if err := before.do(ctx, what, to); err != nil {
				return err
			}
		}
		remote := p.end()
		if remote == nil {
			return nil
		}
		if err := remote.Stop(ctx); err != nil {
			return err
		}
		p.cancel()
		return nil
	}
	remote := p.now()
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
	defer play.letGo()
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
			if errors.Is(err, errTVGone) {
				s.tvs.forget(play.device.ID)
			}
			play.fail(err)
			return
		}
		play.set(func() { play.more = len(rest) > 0 })
		remote := play.start(func() tv.Remote { return s.tvs.play(play.device, items, castStyle(ask.Look, ask.Scale)) })
		if remote == nil {
			play.fail(play.ctx.Err())
			return
		}
		s.log.Info("playing on the TV", "tv", play.device.Name, "kind", play.device.Kind, "anime", ask.AnimeID, "episode", ask.Episode)
		end := s.followTV(play, remote)
		if end == tv.Failed {
			s.tvs.forget(play.device.ID)
		}
		play.letGo()
		replaced := false
		play.set(func() { replaced = play.replaced })
		if end != tv.Ended || len(rest) == 0 || replaced || play.ctx.Err() != nil {
			return
		}
		ask.AnimeID, ask.Episode, _ = parseSessionID(rest[0])
		ask.at, ask.Length, ask.Track, ask.Sound, ask.Delay = 0, 0, nil, nil, 0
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
	if _, err := s.queuedSession(play.ctx, ask.AnimeID, ask.Episode, ask.pick(), ""); err != nil {
		return nil, err
	}
	episodes := []queuedCast{s.castEpisode(play.ctx, ask.AnimeID, ask.Episode, base, play.held, ask.pick(), "")}
	if ask.Next {
		episodes = append(episodes, s.castQueue(play.ctx, ask.AnimeID, ask.Episode, base, play.held, ask.Sub, "")...)
	}
	items, tracks, picks := make([]tv.Item, len(episodes)), map[string]string{}, map[string]string{}
	for i, one := range episodes {
		picks[one.Key] = ask.Sub
		items[i] = tv.Item{Key: one.Key, URL: one.URL, Type: hlsType, Title: one.Title, Subtitle: one.Subtitle, Artwork: one.Artwork}
		if play.device.Kind == tv.AirPlay {
			items[i].URL = strings.TrimSuffix(one.URL, "playlist.m3u8") + "master.m3u8"
		}
		if len(one.Subtitles) > 0 {
			items[i].Track = &tv.Track{URL: one.Subtitles[0].URL, Language: one.Subtitles[0].Language}
			tracks[one.Key] = one.Subtitles[0].URL
		}
	}
	growing := ""
	picks[items[0].Key] = ask.pick()
	if play.device.Kind == tv.Cast && tracks[items[0].Key] != "" && s.tvs.grow(play.ctx, items[0].Key, ask.pick()) {
		growing = items[0].Key
	}
	play.set(func() { play.tracks, play.picks, play.growing, play.checked = tracks, picks, growing, items[0].Key })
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
	free := s.holdForTV(ctx, ask.AnimeID, ask.Episode, started.StreamURL)
	play.set(func() { play.free, play.source = free, started.StreamURL })
	name, err := s.sourceName(ctx, started.StreamURL)
	if err != nil {
		return nil, err
	}
	held := play.held
	held.Source = started.StreamURL
	about := s.castEpisode(ctx, ask.AnimeID, ask.Episode, base, play.held, "", "")
	return []tv.Item{{Key: about.Key, URL: base + "/x/" + s.signGrant(held) + "/" + url.PathEscape(name), Type: videoType(name),
		Title: about.Title, Subtitle: about.Subtitle, Artwork: about.Artwork, At: ask.at, Length: s.lengthForTV(ctx, ask)}}, nil
}

func (s *Server) lengthForTV(ctx context.Context, ask tvAsk) float64 {
	if ask.Length > 0 {
		return ask.Length
	}
	path, ok := s.episodeOnDisk(ctx, ask.AnimeID, ask.Episode)
	if !ok || !s.converts() {
		return 0
	}
	ctx, cancel := context.WithTimeout(ctx, 10*time.Second)
	defer cancel()
	info, err := transcode.NewProber(s.cfg.Tool("ffprobe")).Probe(ctx, path)
	if err != nil {
		return 0
	}
	return info.Duration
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

func (s *Server) subtitlesGrow(ctx context.Context, key, sub string) bool {
	session := s.openedForTV(key, sub)
	return session != nil && !session.Burned() && !s.sourceComplete(ctx, session)
}

func (s *Server) renewSubtitles(play *tvPlay, remote tv.Remote) {
	renewer, can := remote.(tv.Renewer)
	now := remote.State()
	growing, checked, track, sub := "", "", "", ""
	play.set(func() {
		growing, checked, track, sub = play.growing, play.checked, play.tracks[now.Key], play.picks[now.Key]
	})
	if !can || track == "" || now.Phase != tv.Playing && now.Phase != tv.Paused || checked == now.Key && growing != now.Key {
		return
	}
	grows := s.tvs.grow(play.ctx, now.Key, sub)
	play.set(func() {
		if play.checked = now.Key; grows {
			play.growing = now.Key
		}
	})
	if grows {
		return
	}
	if growing != now.Key {
		return
	}
	ctx, cancel := context.WithTimeout(play.ctx, time.Minute)
	defer cancel()
	if err := renewer.RenewTrack(ctx, now.Key, track+"?v=2"); err != nil {
		s.log.Info("the TV keeps the subtitles it has", "tv", play.device.Name, "err", err)
		return
	}
	s.log.Info("the TV has the whole subtitles now", "tv", play.device.Name)
	play.set(func() { play.growing = "" })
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
		next := now.Key != mark.Key
		if next {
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
			s.log.Info("the TV is done", "tv", play.device.Name, "how", now.Phase, "why", now.Why)
			return now.Phase
		}
		s.renewSubtitles(play, remote)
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
	if now.Phase.Over() {
		return
	}
	if play.device.Kind == tv.DLNA {
		s.readyNext(ctx, animeID, episode, now.At, now.Length, func() bool { return play.whole(ctx, s) })
		return
	}
	s.maybeReadyNext(ctx, animeID, episode, now.At, now.Length)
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
