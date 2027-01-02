package server

import (
	"cmp"
	"context"
	"net/http"
	"net/url"
	"os"
	"path"
	"path/filepath"
	"strings"
	"time"

	"golang.org/x/text/encoding"
	"golang.org/x/text/encoding/unicode"
	"golang.org/x/text/transform"

	"yoru/internal/library"
	"yoru/internal/transcode"
)

const (
	watchPrefix = "watch:"
	watchBeat   = 30 * time.Second
)

type watchMedia struct {
	Duration   float64             `json:"duration"`
	Width      int                 `json:"width"`
	Height     int                 `json:"height"`
	PixelShape float64             `json:"pixelShape"`
	Transfer   string              `json:"transfer"`
	Chapters   []transcode.Chapter `json:"chapters"`
}

func (m *watchMedia) info() (*transcode.MediaInfo, bool) {
	if m == nil {
		return &transcode.MediaInfo{}, true
	}
	if m.Duration <= 0 || m.Duration > transcode.LongestVideo {
		return nil, false
	}
	info := &transcode.MediaInfo{Duration: m.Duration, Chapters: transcode.KnownChapters(m.Chapters)}
	if m.Width > 0 && m.Height > 0 {
		info.Video = &transcode.Stream{
			Kind: "video", Width: m.Width, Height: m.Height, PixelShape: m.PixelShape, Transfer: m.Transfer,
		}
	}
	return info, true
}

func (s *Server) watchOpen(w http.ResponseWriter, r *http.Request) {
	if s.streams == nil {
		send(w, http.StatusServiceUnavailable, map[string]any{"error": "playback unavailable"})
		return
	}
	var body struct {
		AnimeID int         `json:"animeId"`
		Episode int         `json:"episode"`
		Source  string      `json:"source"`
		Media   *watchMedia `json:"media"`
	}
	if !decode(w, r, &body) {
		return
	}
	info, ok := body.Media.info()
	if body.AnimeID == 0 || !ok {
		send(w, http.StatusBadRequest, map[string]any{"error": "animeId is required, and media needs a duration"})
		return
	}
	ctx := r.Context()
	source, own := s.localSource(ctx, body.Source)
	if !own {
		if source = body.Source; !s.engineFile(source) {
			send(w, http.StatusBadRequest, map[string]any{"error": "unrecognised source"})
			return
		}
	}
	id := sessionID(body.AnimeID, body.Episode)
	if words := s.originalAway(source, own); words != "" {
		time.AfterFunc(openGrace, func() { s.gaveUpOpening(id, body.AnimeID, body.Episode) })
		send(w, http.StatusNotFound, map[string]any{"error": words, "code": "file-away"})
		return
	}
	if !own {
		s.playback.EnterStage(body.AnimeID, body.Episode, library.Stage{Step: "start"})
		defer s.playback.Opened(context.WithoutCancel(ctx), body.AnimeID, body.Episode)
	}
	session, err := s.streams.Watch(id, source, info)
	if err != nil {
		time.AfterFunc(openGrace, func() { s.gaveUpOpening(id, body.AnimeID, body.Episode) })
		s.fail(w, "open watch session", err)
		return
	}
	if !s.keepOpened(ctx, session, body.AnimeID, body.Episode) {
		send(w, http.StatusConflict, map[string]any{"error": "The episode closed while it was opening. Try again."})
		return
	}
	if ctx.Err() != nil {
		s.goneWhileOpening(ctx, session.ID, body.AnimeID, body.Episode)
		return
	}

	base := "/api/stream/" + session.ID
	tracks := s.subtitleTracks(session, base)
	out := map[string]any{
		"id": session.ID, "url": s.originalURL(r, session, body.Source), "complete": s.sourceComplete(ctx, session),
		"subtitles": tracks, "beat": int(watchBeat.Seconds()),
	}
	if len(tracks) > 0 {
		out["fontsUrl"] = base + "/fonts"
		s.extractFontsAsync(session)
	}
	if !own {
		together, err := s.store.EpisodesTogether(ctx, body.AnimeID, body.Episode, info.Duration)
		if err != nil {
			s.log.Warn("episodes in the same video", "anime", body.AnimeID, "episode", body.Episode, "err", err)
		}
		if len(together) > 1 {
			out["episodes"] = together
		}
	}
	if fromHost(r) {
		if file := s.wholePath(ctx, session, body.AnimeID, body.Episode); file != "" {
			out["path"] = file
		}
	}
	send(w, http.StatusOK, out)
}

func (s *Server) watchDescribe(w http.ResponseWriter, r *http.Request) {
	var body watchMedia
	if !decode(w, r, &body) {
		return
	}
	info, ok := body.info()
	if !ok {
		send(w, http.StatusBadRequest, map[string]any{"error": "duration is required, in seconds"})
		return
	}
	if s.streams == nil || !s.streams.Describe(r.PathValue("id"), info) {
		send(w, http.StatusNotFound, map[string]any{"error": "no such watch session"})
		return
	}
	send(w, http.StatusOK, map[string]any{"ok": true})
}

func (s *Server) engineFile(source string) bool {
	u, err := url.Parse(source)
	return err == nil && s.engineSource(source) && engineFileRoute.MatchString(u.Path)
}

func (s *Server) originalAway(source string, own bool) string {
	if own {
		if _, err := os.Stat(source); err != nil {
			return "Your own file of this episode can't be reached. Connect its drive, or choose a release."
		}
		return ""
	}
	if _, err := os.Stat(s.cfg.CacheDir); s.cfg.CacheDir != "" && err != nil {
		return "The episodes folder can't be reached. Connect its drive and try again."
	}
	return ""
}

func (s *Server) originalURL(r *http.Request, session *transcode.Session, asked string) string {
	engine := s.engineSource(session.Source)
	switch {
	case fromHost(r) && !engine:
		return requestOrigin(r) + asked
	case fromHost(r) && !s.owner.Needed():
		return asked
	}
	name := filepath.Base(session.Source)
	if engine {
		animeID, episode, _ := parseSessionID(session.ID)
		rec, _, _ := s.torrentBehind(r.Context(), animeID, episode, session.Source)
		name = path.Base(cmp.Or(strings.ReplaceAll(rec.FilePath, `\`, "/"), "episode"))
	}
	g := s.newGrant(r, watchPrefix+session.ID, time.Now().Add(externalFor))
	return requestOrigin(r) + "/x/" + s.signGrant(g) + "/" + url.PathEscape(name)
}

func (s *Server) linked(ctx context.Context, source string) (file, engine string, watching bool) {
	if id, ok := strings.CutPrefix(source, watchPrefix); ok {
		if s.streams == nil {
			return "", "", true
		}
		session, open := s.streams.Get(id)
		switch {
		case !open:
			return "", "", true
		case s.engineSource(session.Source):
			return "", session.Source, true
		}
		return session.Source, "", true
	}
	if file, ok := s.localSource(ctx, source); ok {
		return file, "", false
	}
	if s.engineSource(source) {
		return "", source, false
	}
	return "", "", false
}

func (s *Server) sendSidecar(w http.ResponseWriter, file string) {
	raw, err := os.ReadFile(file)
	if err != nil {
		s.subtitlesFailed(w, "subtitle file", err)
		return
	}
	text, _, err := transform.Bytes(unicode.BOMOverride(encoding.Nop.NewDecoder()), asUTF8(raw))
	if err != nil {
		s.subtitlesFailed(w, "subtitle file", err)
		return
	}
	w.Header().Set("X-Yoru-Complete", "true")
	sendTrack(w, text)
}

func (s *Server) converted(w http.ResponseWriter, r *http.Request) (*transcode.Session, bool) {
	session, ok := s.stream(w, r)
	if ok && session.Original() {
		send(w, http.StatusConflict, map[string]any{
			"error": "This session plays the original file. Open a stream to convert the episode.",
			"code":  "watch-only",
		})
		return nil, false
	}
	return session, ok
}
