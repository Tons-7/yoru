package server

import (
	"bytes"
	"cmp"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"maps"
	"math"
	"net/http"
	"net/http/httptest"
	"net/url"
	"slices"
	"strconv"
	"strings"
	"time"

	"golang.org/x/text/language"

	"yoru/internal/transcode"
)

const (
	castEpisodePrefix = "castep:"
	castQueued        = 12
	tvAhead           = 20.0
	pageWins          = 45 * time.Second
)

type castTrack struct {
	Index    int    `json:"index"`
	Language string `json:"language,omitempty"`
	Title    string `json:"title,omitempty"`
	URL      string `json:"url"`
}

type queuedCast struct {
	Key       string      `json:"key"`
	URL       string      `json:"url"`
	Title     string      `json:"title"`
	Subtitle  string      `json:"subtitle"`
	Artwork   string      `json:"artwork,omitempty"`
	Subtitles []castTrack `json:"subtitles"`
}

func (s *Server) castQueue(ctx context.Context, animeID, episode int, base string, held grant, subLang, quality string) []queuedCast {
	out := []queuedCast{}
	prefs, err := s.store.Prefs(ctx, animeID)
	if err != nil || !prefs.Bool("playback.autonext") {
		return out
	}
	n := castQueued
	if ask, err := strconv.Atoi(prefs.String("playback.still_watching")); err == nil && ask > 0 {
		n = min(n, ask)
	}
	picks, _, err := s.store.PlayOrder(ctx, animeID, episode, n)
	if err != nil {
		s.log.Warn("cast queue", "anime", animeID, "episode", episode, "err", err)
		return out
	}
	for _, p := range picks {
		out = append(out, s.castEpisode(ctx, p.AnimeID, p.Episode, base, held, subLang, quality))
	}
	return out
}

func (s *Server) castEpisode(ctx context.Context, animeID, episode int, base string, held grant, subLang, quality string) queuedCast {
	held.Source, held.Quality = fmt.Sprintf("%s%s:%s", castEpisodePrefix, sessionID(animeID, episode), subLang), quality
	root := base + "/c/" + s.signGrant(held) + "/"
	subLang = readTVPick(subLang).Lang
	item := queuedCast{
		Key: sessionID(animeID, episode), URL: root + "playlist.m3u8", Title: s.store.ShownTitle(ctx, animeID),
		Subtitle: "Episode " + strconv.Itoa(episode), Artwork: s.store.BannerOf(ctx, animeID), Subtitles: []castTrack{},
	}
	if subLang != "" {
		track := castTrack{Language: subLang, URL: root + "sub-auto.vtt"}
		if subLang == languageAsSet || subLang == unnamedLanguage {
			track.Language = ""
		}
		item.Subtitles = append(item.Subtitles, track)
	}
	return item
}

func parseCastEpisode(source string) (animeID, episode int, lang string, ok bool) {
	rest, found := strings.CutPrefix(source, castEpisodePrefix)
	if !found {
		return 0, 0, "", false
	}
	id, lang, _ := strings.Cut(rest, ":")
	animeID, episode, ok = parseSessionID(id)
	return animeID, episode, lang, ok
}

type tvPick struct {
	Lang  string
	Track *int
	Sound *int
	Delay float64
}

func (p tvPick) String() string {
	extra := url.Values{}
	if p.Track != nil {
		extra.Set("track", strconv.Itoa(*p.Track))
	}
	if p.Sound != nil {
		extra.Set("sound", strconv.Itoa(*p.Sound))
	}
	if p.Delay != 0 {
		extra.Set("delay", strconv.FormatFloat(p.Delay, 'f', -1, 64))
	}
	if len(extra) == 0 {
		return p.Lang
	}
	return p.Lang + "~" + extra.Encode()
}

func readTVPick(text string) tvPick {
	lang, rest, more := strings.Cut(text, "~")
	pick := tvPick{Lang: lang}
	if !more {
		return pick
	}
	extra, err := url.ParseQuery(rest)
	if err != nil {
		return pick
	}
	number := func(name string) *int {
		n, err := strconv.Atoi(extra.Get(name))
		if err != nil || n < 0 {
			return nil
		}
		return &n
	}
	pick.Track, pick.Sound = number("track"), number("sound")
	if delay, err := strconv.ParseFloat(extra.Get("delay"), 64); err == nil && !math.IsNaN(delay) && !math.IsInf(delay, 0) {
		pick.Delay = delay
	}
	return pick
}

func (p tvPick) in(tracks []transcode.Stream) (int, bool) {
	if p.Track == nil {
		return 0, false
	}
	at := slices.IndexFunc(tracks, func(sub transcode.Stream) bool { return sub.Index == *p.Track })
	if at < 0 {
		return 0, false
	}
	named := tracks[at].Language
	known := p.Lang != languageAsSet && p.Lang != unnamedLanguage && named != "" && named != unnamedLanguage
	return *p.Track, !known || sameLanguage(named, p.Lang)
}

type tvOpen struct {
	done chan struct{}
	id   string
	err  error
}

func tvKey(animeID, episode int, lang, quality string) string {
	return fmt.Sprintf("%s:%s:%s", sessionID(animeID, episode), lang, quality)
}

func (s *Server) queuedSession(ctx context.Context, animeID, episode int, lang, quality string) (string, error) {
	key := tvKey(animeID, episode, lang, quality)
	s.tvMu.Lock()
	o := s.tvOpens[key]
	if o != nil && s.spent(o) {
		o = nil
	}
	if o == nil {
		maps.DeleteFunc(s.tvOpens, func(_ string, old *tvOpen) bool { return s.spent(old) })
		o = &tvOpen{done: make(chan struct{})}
		s.tvOpens[key] = o
		go s.openForTV(o, animeID, episode, lang, quality)
	}
	s.tvMu.Unlock()
	select {
	case <-o.done:
		return o.id, o.err
	case <-ctx.Done():
		return "", ctx.Err()
	}
}

func (s *Server) spent(o *tvOpen) bool {
	select {
	case <-o.done:
		_, live := s.streams.Get(o.id)
		return o.err != nil || !live
	default:
		return false
	}
}

func (s *Server) openForTV(o *tvOpen, animeID, episode int, lang, quality string) {
	defer close(o.done)
	ctx, cancel := detached(5 * time.Minute)
	defer cancel()
	var started struct {
		StreamURL string `json:"streamUrl"`
	}
	pick := readTVPick(lang)
	if o.err = within(ctx, s.play, http.MethodPost, "/api/play", map[string]any{"animeId": animeID, "episode": episode},
		&started); o.err != nil {
		return
	}
	if started.StreamURL == "" {
		o.err = errors.New("Yoru found nothing to play for this episode.")
		return
	}
	q := url.Values{"id": {strconv.Itoa(animeID)}, "episode": {strconv.Itoa(episode)}, "source": {started.StreamURL},
		"audio": {s.preferences(ctx, animeID).Audio}, "quality": {quality}, "caps": {tvCaps}}
	if prefs, err := s.store.Prefs(ctx, animeID); err == nil {
		for _, name := range []string{"voice", "night", "headphones", "mono", "boost"} {
			q.Set(name, prefs.String("playback."+name))
		}
	}
	if pick.Sound != nil {
		q.Set("track", strconv.Itoa(*pick.Sound))
	}
	var opened struct {
		ID string `json:"id"`
	}
	if o.err = within(ctx, s.streamOpen, http.MethodPost, "/api/stream/open?"+q.Encode(), nil, &opened); o.err != nil {
		return
	}
	o.id = opened.ID
	if session, ok := s.streams.Get(o.id); ok {
		if drawn := s.drawnForTV(ctx, session, animeID, lang, quality); drawn != nil {
			if s.holdWhileWatching(ctx, drawn) {
				s.downloader.Hold(drawn.ID)
			}
			s.letGo(session.ID)
			o.id = drawn.ID
		} else {
			s.tvHold(session, true)
		}
	}
	s.log.Info("cast queue opened the next episode for the TV", "anime", animeID, "episode", episode, "session", o.id)
}

func (s *Server) drawnForTV(ctx context.Context, session *transcode.Session, animeID int, lang, quality string) *transcode.Session {
	pick := readTVPick(lang)
	if pick.Lang == "" {
		return nil
	}
	track, found := 0, false
	if _, picture := pick.in(pictureTracks(session)); !picture {
		track, found = s.tvTrack(ctx, session, textTracks(session), animeID, lang)
	}
	if found {
		if prefs, err := s.store.Prefs(ctx, animeID); err != nil || !prefs.Bool("cast.burn_subtitles") {
			return nil
		}
	} else if track, found = s.tvTrack(ctx, session, pictureTracks(session), animeID, lang); !found {
		return nil
	}
	drawn, err := s.burnedSession(ctx, session, track, pick.Delay, s.streamWant(ctx, animeID, quality))
	if err != nil {
		s.log.Info("the TV's next episode goes without subtitles drawn in", "session", session.ID, "err", err)
		return nil
	}
	s.tvHold(drawn, true)
	drawn.SetAudioTrack(session.AudioTrack())
	drawn.SetSound(session.Sound())
	return drawn
}

func within(ctx context.Context, h http.HandlerFunc, method, target string, body, out any) error {
	var in io.Reader
	if body != nil {
		raw, err := json.Marshal(body)
		if err != nil {
			return err
		}
		in = bytes.NewReader(raw)
	}
	req := httptest.NewRequestWithContext(ctx, method, target, in)
	req.Header.Set("Content-Type", "application/json")
	rec := httptest.NewRecorder()
	h(rec, req)
	if rec.Code >= http.StatusMultipleChoices {
		var answer struct {
			Error string `json:"error"`
		}
		json.Unmarshal(rec.Body.Bytes(), &answer)
		return errors.New(cmp.Or(answer.Error, http.StatusText(rec.Code)))
	}
	return json.Unmarshal(rec.Body.Bytes(), out)
}

func sameLanguage(a, b string) bool {
	if a == "" || b == "" || strings.EqualFold(a, b) {
		return a != "" && b != ""
	}
	ta, errA := language.Parse(a)
	tb, errB := language.Parse(b)
	if errA != nil || errB != nil || ta == language.Und || tb == language.Und {
		return false
	}
	baseA, _ := ta.Base()
	baseB, _ := tb.Base()
	return baseA == baseB
}

func (s *Server) tvEstimate(key string, at float64, now time.Time) (played float64, save bool) {
	s.tvMu.Lock()
	defer s.tvMu.Unlock()
	w := s.tvSeen[key]
	if w == nil {
		maps.DeleteFunc(s.tvSeen, func(_ string, old *tvWatch) bool { return now.Sub(old.savedAt) > 6*time.Hour })
		s.tvSeen[key] = &tvWatch{at: at, savedAt: now, from: at, began: now}
		return 0, false
	}
	if at < w.at {
		w.from, w.began, w.ended = at, now, false
		w.at, w.savedAt = at, now
		return 0, false
	}
	if at == w.at || now.Sub(w.savedAt) < 10*time.Second {
		return 0, false
	}
	played = min(at-w.at, now.Sub(w.savedAt).Seconds())
	w.at, w.savedAt = at, now
	return played, now.Sub(s.pageReported[key]) >= pageWins
}

type tvWatch struct {
	at      float64
	savedAt time.Time

	from  float64
	began time.Time
	ended bool
}

func (s *Server) tvEnds(key string, duration float64, now time.Time) (played float64, save bool) {
	s.tvMu.Lock()
	defer s.tvMu.Unlock()
	w := s.tvSeen[key]
	if w == nil || w.ended || now.Sub(w.began).Seconds() < (duration-w.from)/2 || now.Sub(s.pageReported[key]) < pageWins {
		return 0, false
	}
	played = min(max(0, duration-w.at), now.Sub(w.savedAt).Seconds())
	w.at, w.savedAt, w.ended = duration, now, true
	return played, true
}

func (s *Server) noteTV(session *transcode.Session, n int) {
	animeID, episode, ok := parseSessionID(session.ID)
	if !ok || session.Info == nil {
		return
	}
	at := max(0, session.SegmentStart(n)-tvAhead)
	key, now := sessionID(animeID, episode), time.Now()
	played, save := s.tvEstimate(key, at, now)
	if n == session.Segments-1 {
		if last, ends := s.tvEnds(key, session.Info.Duration, now); ends {
			at, played, save = session.Info.Duration, played+last, true
		}
	}
	if !save {
		return
	}
	go func() {
		ctx, cancel := detached(30 * time.Second)
		defer cancel()
		if _, err := s.savePosition(ctx, animeID, episode, at, session.Info.Duration, played); err != nil {
			s.log.Warn("save the TV's progress", "anime", animeID, "episode", episode, "err", err)
		}
		s.maybeReadyNext(ctx, animeID, episode, at, session.Info.Duration)
	}()
}
