package server

import (
	"bytes"
	"compress/gzip"
	"context"
	"crypto/sha1"
	"encoding/hex"
	"errors"
	"fmt"
	"hash/fnv"
	"io/fs"
	"maps"
	"net/http"
	"net/url"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"

	"golang.org/x/text/unicode/norm"

	"yoru/internal/library"
	"yoru/internal/proc"
	"yoru/internal/sound"
	"yoru/internal/store"
	"yoru/internal/torrent"
	"yoru/internal/transcode"
)

func (s *Server) streamOpen(w http.ResponseWriter, r *http.Request) {
	if s.streams == nil {
		send(w, http.StatusServiceUnavailable, map[string]any{"error": "transcoder unavailable"})
		return
	}

	animeID, _ := strconv.Atoi(r.URL.Query().Get("id"))
	episode, _ := strconv.Atoi(r.URL.Query().Get("episode"))
	if animeID == 0 {
		send(w, http.StatusBadRequest, map[string]any{"error": "id is required"})
		return
	}

	source := r.URL.Query().Get("source")
	if source == "" {
		send(w, http.StatusBadRequest, map[string]any{
			"error": "source is required; start playback first to obtain a stream url",
		})
		return
	}

	path, own := s.localSource(r.Context(), source)
	if own {
		source = path
	} else if !s.engineSource(source) {
		send(w, http.StatusBadRequest, map[string]any{"error": "unrecognised source"})
		return
	}

	if !s.streams.Installed() {
		send(w, http.StatusServiceUnavailable, map[string]any{
			"error": "Watching in the browser needs the transcoder, which isn't installed.",
			"code":  "no-transcoder",
		})
		return
	}

	id := sessionID(animeID, episode)
	if s.playback != nil && s.engineSource(source) {
		s.playback.EnterStage(animeID, episode, library.Stage{Step: "start"})
		defer s.playback.Opened(context.WithoutCancel(r.Context()), animeID, episode)
	}
	want := s.streamWant(r.Context(), animeID, r.URL.Query().Get("quality"))
	want.Keep = r.URL.Query().Get("keep") == "1"
	session, err := s.openStream(r, id, source, s.readablePath(r.Context(), animeID, episode, source), want)
	if err != nil {
		gone := r.Context().Err() != nil
		time.AfterFunc(openGrace, func() {
			if gone {
				s.leftWhileOpening(id, animeID, episode)
			} else {
				s.gaveUpOpening(id, animeID, episode)
			}
		})
		if gone && s.playback != nil {
			s.playback.ResumeYielded(context.WithoutCancel(r.Context()))
		}
		s.log.Error("open stream", "err", err)
		status, words := openWords(err)
		if own && errors.Is(err, transcode.ErrUnreadable) {
			words = "Your own file of this episode can't be played. If it's still being copied, try again when that's done. You can also choose a release."
		} else if _, ok := errors.AsType[*fs.PathError](err); ok && s.cfg.CacheDir != "" {
			if _, away := os.Stat(s.cfg.CacheDir); away != nil {
				words = "The episodes folder can't be reached. Connect its drive and try again."
			}
		}
		send(w, status, map[string]any{"error": words})
		return
	}
	id = session.ID
	if r.Context().Err() != nil {
		s.goneWhileOpening(r.Context(), id, animeID, episode)
		return
	}

	if !s.keepOpened(r.Context(), session, animeID, episode) {
		send(w, http.StatusConflict, map[string]any{"error": "The episode closed while it was opening. Try again."})
		return
	}

	if !want.Keep {
		at, _ := strconv.Atoi(r.URL.Query().Get("at"))
		go s.prestart(session, animeID, episode, at)
	}

	base := "/api/stream/" + id
	body := map[string]any{
		"id":         id,
		"key":        session.Key,
		"playlist":   base + "/playlist.m3u8",
		"duration":   session.Info.Duration,
		"plan":       session.CurrentPlan(),
		"video":      session.Info.Video,
		"audio":      session.Info.Audio,
		"audioTrack": session.AudioTrack(),
		"sound":      session.Sound(),
		"complete":   s.sourceComplete(r.Context(), session),
	}

	if s.rebind == nil || s.bound() {
		airplay := s.newGrant(r, castPrefix+id, time.Now().Add(externalFor))
		body["airplay"] = s.tvBase(r) + "/c/" + s.signGrant(airplay) + "/master.m3u8"
	}

	tracks := s.subtitleTracks(session, base)
	body["subtitles"] = tracks
	body["fonts"] = []any{}
	if slices.ContainsFunc(tracks, func(t transcode.Track) bool { return !t.Pictures }) {
		body["fontsUrl"] = base + "/fonts"
		s.extractFontsAsync(session)
	}
	if len(tracks) == 0 && len(session.Info.Subtitles) > 0 {
		body["imageSubtitles"] = true
	}
	body["unshownSubtitles"] = unshownSubtitles(session.Info)

	send(w, http.StatusOK, body)
}

func (s *Server) openStream(r *http.Request, id, source, readable string, want transcode.Want) (*transcode.Session, error) {
	q := r.URL.Query()
	caps, again := transcode.ParseCaps(q.Get("caps")), q.Get("again")
	session, err := s.streams.OpenFor(r.Context(), id, source, readable, caps, want)
	if err != nil || r.Context().Err() != nil {
		return session, err
	}
	held := again == session.Key && session.Holders() > 1
	holders := session.Holders()
	if held {
		holders--
	}
	alone := holders <= 1
	track := session.AudioTrack()
	if want := q.Get("audio"); !alone || session.ApplyAudioPreference(want) {
		track = transcode.ChooseAudio(session.Info, want)
	}
	if n, err := strconv.Atoi(q.Get("track")); err == nil && n >= 0 && n < len(session.Info.Audio) {
		track = n
	}
	wanted, _ := soundFromQuery(r, session.Sound())
	if !sound.ValidVoice(wanted.Voice) || !sound.ValidBoost(wanted.Boost) {
		wanted = session.Sound()
	}
	wanted = sound.Normalized(wanted)
	if alone || track == session.AudioTrack() && wanted == session.Sound() {
		if held {
			s.streams.Close(session.ID)
		}
		if alone {
			session.SetAudioTrack(track)
			session.SetSound(wanted)
		}
		return session, nil
	}

	mix := fnv.New32a()
	fmt.Fprintf(mix, "%+v", wanted)
	defer s.letGo(session.ID)
	for n := 0; ; n++ {
		name := fmt.Sprintf("%s-own%d-%08x", id, track, mix.Sum32())
		if n > 0 {
			name += fmt.Sprintf("-n%d", n)
		}
		own, err := s.streams.OpenFor(r.Context(), name, source, readable, caps, want)
		if err != nil {
			return nil, err
		}
		held, holders := again == own.Key && own.Holders() > 1, own.Holders()
		if held {
			holders--
		}
		if holders > 1 && (own.AudioTrack() != track || own.Sound() != wanted) {
			s.letGo(own.ID)
			continue
		}
		if held {
			s.streams.Close(own.ID)
		}
		if holders <= 1 {
			own.SetAudioTrack(track)
			own.SetSound(wanted)
		}
		return own, nil
	}
}

func (s *Server) letGo(id string) {
	if s.streams.Close(id) {
		s.downloader.Release(id)
		s.SessionGone(id)
	}
}

var openGrace = 3 * time.Second

func (s *Server) gaveUpOpening(id string, animeID, episode int) {
	if s.playback == nil {
		return
	}
	if _, opening := s.playback.Stage(animeID, episode); opening {
		return
	}
	ctx, cancel := detached(30 * time.Second)
	defer cancel()
	s.openFailed(ctx, id, animeID, episode)
	s.playback.ResumeYielded(ctx)
}

func (s *Server) goneWhileOpening(ctx context.Context, id string, animeID, episode int) {
	s.letGo(id)
	time.AfterFunc(openGrace, func() { s.leftWhileOpening(id, animeID, episode) })
	if s.playback != nil {
		s.playback.ResumeYielded(context.WithoutCancel(ctx))
	}
}

func (s *Server) leftWhileOpening(id string, animeID, episode int) {
	if s.playback == nil || s.streaming(animeID, episode) {
		return
	}
	if _, opening := s.playback.Stage(animeID, episode); opening {
		return
	}
	ctx, cancel := detached(30 * time.Second)
	defer cancel()
	s.downloader.Release(id)
	s.leftEpisode(ctx, id, animeID, episode)
}

func (s *Server) openFailed(ctx context.Context, id string, animeID, episode int) {
	if s.playback == nil || s.playback.InWindow(animeID, episode) {
		return
	}
	if _, reading := s.stillReading(ctx, animeID, episode); reading {
		return
	}
	s.downloader.Release(id)
	if err := s.store.UnpinEpisode(ctx, animeID, strconv.Itoa(episode)); err != nil {
		s.log.Warn("unpin", "anime", animeID, "episode", episode, "err", err)
	}
}

func openWords(err error) (status int, words string) {
	switch {
	case errors.Is(err, transcode.ErrNoLength):
		return http.StatusUnprocessableEntity, "This file doesn't say how long it is, so it can't play here. Play it in mpv, or choose another release."
	case errors.Is(err, transcode.ErrNotVideo), errors.Is(err, transcode.ErrUnreadable):
		return http.StatusUnprocessableEntity, "This file can't be played. Choose another release."
	case errors.Is(err, transcode.ErrProbeTimeout):
		return http.StatusBadGateway, "The start of the episode didn't arrive. Try again or choose another release."
	}
	return http.StatusBadGateway, "The episode couldn't be opened. Try again or choose another release."
}

func (s *Server) streamWant(ctx context.Context, animeID int, quality string) transcode.Want {
	var want transcode.Want
	if step, ok := transcode.Steps[quality]; ok {
		want.Height, want.Rate = step[0], step[1]
	}
	if prefs, err := s.store.Prefs(ctx, animeID); err == nil {
		want.Soften = prefs.Bool("playback.soften_flashing")
	}
	return want
}

func (s *Server) prestart(session *transcode.Session, animeID, episode, at int) {
	ctx, cancel := detached(30 * time.Second)
	defer cancel()

	from := session.SegmentAt(float64(max(at, 0)))
	if at <= 0 {
		from = s.resumeSegment(ctx, session, animeID, episode)
	}
	if err := session.Prestart(from); err != nil {
		s.log.Debug("prestart encoder", "session", session.ID, "from", from, "err", err)
	}
}

func (s *Server) resumeSegment(ctx context.Context, session *transcode.Session, animeID, episode int) int {
	if at, err := s.store.ResumeAt(ctx, animeID, strconv.Itoa(episode)); err == nil && at > 0 {
		return session.SegmentAt(at)
	}
	return 0
}

func unshownSubtitles(info *transcode.MediaInfo) []string {
	languages := []string{}
	for _, sub := range info.Subtitles {
		if sub.Codec != "" && !transcode.Renderable(sub.Codec) && !transcode.PictureSubtitle(sub.Codec) {
			languages = append(languages, sub.Language)
		}
	}
	return languages
}

func (s *Server) subtitleTracks(session *transcode.Session, base string) []transcode.Track {
	tracks := []transcode.Track{}
	for _, sub := range session.Info.Subtitles {
		pictures := transcode.PictureSubtitle(sub.Codec)
		if !transcode.Renderable(sub.Codec) && !pictures {
			continue
		}
		url := fmt.Sprintf("%s/subtitle/%d", base, sub.Index)
		if pictures {
			url = fmt.Sprintf("%s/pgs/%d", base, sub.Index)
		}
		tracks = append(tracks, transcode.Track{
			Index:    sub.Index,
			Language: sub.Language,
			Title:    sub.Title,
			Codec:    sub.Codec,
			Default:  sub.Default,
			Forced:   sub.Forced,
			URL:      url,
			Pictures: pictures,
		})
	}
	for i, side := range sidecars(session.Source) {
		tracks = append(tracks, transcode.Track{
			Index:    sidecarOffset + i,
			Language: side.language,
			Title:    side.title,
			Codec:    side.codec,
			URL:      fmt.Sprintf("%s/subtitle/%d", base, sidecarOffset+i),
		})
	}
	return tracks
}

const sidecarOffset = 1000

type sidecar struct{ path, language, title, codec string }

var sidecarCodecs = map[string]string{".ass": "ass", ".ssa": "ssa", ".srt": "subrip", ".vtt": "webvtt"}

var sidecarFolders = []string{"subs", "sub", "subtitles", "ass"}

func plainStem(name string) string {
	return norm.NFC.String(strings.ToLower(strings.TrimSuffix(name, filepath.Ext(name))))
}

func sidecars(video string) []sidecar {
	if video == "" || strings.Contains(video, "://") {
		return nil
	}
	dir, file := filepath.Split(video)
	beside, err := os.ReadDir(dir)
	if err != nil {
		return nil
	}
	others := map[string]bool{}
	out := sidecarsIn(dir, beside, plainStem(file), others)
	for _, e := range beside {
		if e.IsDir() && slices.Contains(sidecarFolders, strings.ToLower(e.Name())) {
			folder := filepath.Join(dir, e.Name())
			within, _ := os.ReadDir(folder)
			out = append(out, sidecarsIn(folder, within, plainStem(file), others)...)
		}
	}
	return out
}

func sidecarsIn(dir string, entries []os.DirEntry, stem string, others map[string]bool) []sidecar {
	for _, e := range entries {
		if !e.IsDir() && sidecarCodecs[strings.ToLower(filepath.Ext(e.Name()))] == "" {
			others[plainStem(e.Name())] = true
		}
	}
	var out []sidecar
	for _, e := range entries {
		codec := sidecarCodecs[strings.ToLower(filepath.Ext(e.Name()))]
		if codec == "" || e.IsDir() {
			continue
		}
		rest, ok := strings.CutPrefix(plainStem(e.Name()), stem)
		if !ok || (rest != "" && rest[0] != '.') {
			continue
		}
		side := sidecar{path: filepath.Join(dir, e.Name()), codec: codec}
		label := strings.TrimPrefix(rest, ".")
		lang, _, _ := strings.Cut(label, ".")
		if strings.Trim(lang, "0123456789") == "" && others[stem+"."+lang] {
			continue
		}
		if front, region, ok := strings.Cut(strings.ReplaceAll(lang, "_", "-"), "-"); ok && len(region) >= 2 && len(region) <= 4 {
			lang = front
		}
		if len(lang) >= 2 && len(lang) <= 3 || lang == "english" {
			side.language = lang
		}
		if side.language == "" || label != side.language {
			side.title = label
		}
		out = append(out, side)
	}
	return out
}

const looseFontBytes = 32 << 20

func looseFonts(video, into string) []transcode.FontFile {
	if !slices.ContainsFunc(sidecars(video), func(side sidecar) bool { return side.codec == "ass" || side.codec == "ssa" }) {
		return nil
	}
	dir := filepath.Dir(video)
	beside, _ := os.ReadDir(dir)
	var out []transcode.FontFile
	left := int64(looseFontBytes)
	for _, e := range beside {
		if !e.IsDir() || !slices.Contains([]string{"fonts", "font"}, strings.ToLower(e.Name())) {
			continue
		}
		files, _ := os.ReadDir(filepath.Join(dir, e.Name()))
		for _, f := range files {
			ext := strings.ToLower(filepath.Ext(f.Name()))
			info, err := f.Info()
			if !slices.Contains([]string{".ttf", ".otf", ".ttc"}, ext) || err != nil || !info.Mode().IsRegular() || info.Size() > left {
				continue
			}
			name := fmt.Sprintf("beside-%d%s", len(out), ext)
			raw, err := os.ReadFile(filepath.Join(dir, e.Name(), f.Name()))
			if err != nil || os.MkdirAll(into, 0o755) != nil || os.WriteFile(filepath.Join(into, name), raw, 0o644) != nil {
				continue
			}
			left -= info.Size()
			out = append(out, transcode.FontFile{Name: name})
		}
	}
	return out
}

func (s *Server) extractFontsAsync(session *transcode.Session) {
	if s.subtitles == nil {
		return
	}
	id, key := session.ID, session.Dir()

	s.fontsMu.Lock()
	if _, known := s.fonts[key]; known {
		s.fontsMu.Unlock()
		return
	}
	if _, running := s.fontJobs[key]; running {
		s.fontsMu.Unlock()
		return
	}
	s.fontJobs[key] = struct{}{}
	s.fontsMu.Unlock()

	go func() {
		ctx, cancel := detached(5 * time.Minute)
		defer cancel()

		complete := s.sourceComplete(ctx, session)
		found, err := s.subtitles.ExtractFonts(ctx, s.readable(ctx, session), session.Dir(), session.Info.Attachments, complete)
		if err != nil {
			s.log.Info("fonts not ready", "session", id, "err", err)
			s.fontsMu.Lock()
			delete(s.fontJobs, key)
			s.fontsMu.Unlock()
			return
		}

		fonts := []transcode.FontFile{}
		for _, f := range append(found, looseFonts(session.Source, filepath.Join(session.Dir(), "fonts"))...) {
			raw, err := os.ReadFile(filepath.Join(session.Dir(), "fonts", f.Name))
			if err != nil {
				continue
			}
			sum := sha1.Sum(raw)
			f.URL = "/api/font/" + hex.EncodeToString(sum[:]) + "/" + f.Name
			fonts = append(fonts, f)
		}

		s.fontsMu.Lock()
		if _, live := s.fontJobs[key]; live {
			s.fonts[key] = fonts
			delete(s.fontJobs, key)
		}
		s.fontsMu.Unlock()

		s.log.Debug("fonts extracted", "session", id, "count", len(fonts))
	}()
}

func (s *Server) streamFonts(w http.ResponseWriter, r *http.Request) {
	session, ok := s.streams.Get(r.PathValue("id"))
	if !ok {
		send(w, http.StatusOK, map[string]any{"ready": false, "extracting": false, "fonts": []any{}})
		return
	}

	s.fontsMu.Lock()
	fonts, done := s.fonts[session.Dir()]
	_, running := s.fontJobs[session.Dir()]
	s.fontsMu.Unlock()

	if !done && !running {
		s.extractFontsAsync(session)
		running = true
	}
	if !done {
		send(w, http.StatusOK, map[string]any{
			"ready": false, "extracting": running, "fonts": []any{},
		})
		return
	}
	send(w, http.StatusOK, map[string]any{"ready": true, "fonts": fonts})
}

func (s *Server) engineSource(source string) bool {
	u, err := url.Parse(source)
	if err != nil || (u.Scheme != "http" && u.Scheme != "https") {
		return false
	}
	return s.playback != nil && strings.EqualFold(u.Host, s.playback.EngineAddr())
}

var localRoute = regexp.MustCompile(`^/api/local/(\d+)/stream$`)

func (s *Server) localSource(ctx context.Context, source string) (string, bool) {
	m := localRoute.FindStringSubmatch(source)
	if m == nil {
		return "", false
	}
	id, _ := strconv.Atoi(m[1])
	f, err := s.store.LocalFile(ctx, id)
	if err != nil || f.ID == 0 || f.Path == "" {
		return "", false
	}
	return f.Path, true
}

func (s *Server) readable(ctx context.Context, session *transcode.Session) string {
	animeID, episode, ok := parseSessionID(session.ID)
	if !ok {
		return session.Source
	}
	return s.readablePath(ctx, animeID, episode, session.Source)
}

func (s *Server) readablePath(ctx context.Context, animeID, episode int, fallback string) string {
	if !isTorrentSource(fallback) {
		return fallback
	}
	rec, found, err := s.torrentBehind(ctx, animeID, episode, fallback)
	if err != nil || !found {
		return fallback
	}
	path := s.cachePath(rec)
	if path == "" || s.cache != nil && s.cache.Downloaded(ctx, rec.InfoHash) == 0 {
		return fallback
	}
	return path
}

func (s *Server) torrentBehind(ctx context.Context, animeID, episode int, source string) (store.TorrentRecord, bool, error) {
	key := strconv.Itoa(episode)
	if u, err := url.Parse(source); err == nil {
		if m := engineFileRoute.FindStringSubmatch(u.Path); m != nil {
			engineID, _ := strconv.Atoi(m[1])
			file, _ := strconv.Atoi(m[2])
			if rec, found, err := s.store.TorrentInEngine(ctx, animeID, key, engineID, file); err == nil && found {
				return rec, true, nil
			}
		}
	}
	return s.store.TorrentForEpisode(ctx, animeID, key)
}

func (s *Server) DownloadBehind(ctx context.Context, id string) (hash string, file int, ok bool) {
	animeID, episode, named := parseSessionID(id)
	session, open := s.streams.Peek(id)
	if !named || !open || !isTorrentSource(session.Source) {
		return "", 0, false
	}
	rec, found, err := s.torrentBehind(ctx, animeID, episode, session.Source)
	return rec.InfoHash, rec.FileIndex, err == nil && found
}

func (s *Server) cachePath(rec store.TorrentRecord) string {
	if rec.FilePath == "" {
		return ""
	}
	var inPack []string
	for part := range strings.SplitSeq(rec.FilePath, "/") {
		inPack = append(inPack, torrent.SafeName(part))
	}
	var candidates []string
	for _, folder := range torrent.DiskNames(rec.Name, rec.InfoHash) {
		candidates = append(candidates, filepath.Join(append([]string{s.cfg.CacheDir, folder}, inPack...)...))
	}
	for _, file := range torrent.DiskNames(rec.FilePath, rec.InfoHash) {
		candidates = append(candidates, filepath.Join(s.cfg.CacheDir, file))
	}
	for _, p := range candidates {
		if !torrent.Within(s.cfg.CacheDir, p) {
			continue
		}
		if info, err := os.Stat(p); err == nil && !info.IsDir() {
			return p
		}
	}
	return ""
}

func (s *Server) streamPlaylist(w http.ResponseWriter, r *http.Request) {
	session, ok := s.converted(w, r)
	if !ok {
		return
	}
	w.Header().Set("Content-Type", "application/vnd.apple.mpegurl")
	w.Header().Set("Cache-Control", "no-store")
	w.Write([]byte(session.Playlist()))
}

func (s *Server) streamInit(w http.ResponseWriter, r *http.Request) {
	session, ok := s.converted(w, r)
	if !ok {
		return
	}

	from := 0
	if !session.Kept() {
		animeID, episode, _ := parseSessionID(session.ID)
		from = s.resumeSegment(r.Context(), session, animeID, episode)
	}
	path, err := session.WaitInit(r.Context(), from, 60*time.Second)
	if err != nil {
		if !unconvertible(w, err) {
			s.fail(w, "stream init", err)
		}
		return
	}
	session.ServedInit()
	serveFile(w, r, path, "video/mp4")
}

func unconvertible(w http.ResponseWriter, err error) bool {
	u, ok := errors.AsType[*transcode.Unconvertible](err)
	if ok {
		send(w, http.StatusUnprocessableEntity, map[string]any{"error": u.Error(), "code": "unconvertible"})
	}
	if errors.Is(err, transcode.ErrSourceLost) || errors.Is(err, transcode.ErrCutOff) {
		send(w, http.StatusFailedDependency, map[string]any{"error": "Yoru can't read this part of the file.", "code": "unreadable"})
		return true
	}
	return ok
}

func (s *Server) streamSegment(w http.ResponseWriter, r *http.Request) {
	session, ok := s.converted(w, r)
	if !ok {
		return
	}

	n, err := strconv.Atoi(strings.TrimSuffix(r.PathValue("segment"), ".mp4"))
	if err != nil || n < 0 {
		send(w, http.StatusBadRequest, map[string]any{"error": "invalid segment"})
		return
	}
	if session.Segments > 0 && n >= session.Segments {
		send(w, http.StatusNotFound, map[string]any{"error": "no such segment"})
		return
	}
	if session.Kept() && !fromHost(r) {
		var done func()
		w, done = s.serving(w)
		defer done()
	}

	if err := session.WaitSegment(r.Context(), n, 90*time.Second); err != nil {
		s.log.Warn("segment", "session", session.ID, "n", n, "err", err)
		if !unconvertible(w, err) {
			http.Error(w, "segment unavailable", http.StatusGatewayTimeout)
		}
		return
	}
	generation, _ := strconv.Atoi(r.URL.Query().Get("g"))
	if session.InitStale() || !session.Kept() && session.Outdated(generation) {
		send(w, http.StatusConflict, map[string]any{"error": "the stream restarted", "code": "reopen"})
		return
	}
	seg, err := session.OpenSegment(n)
	if errors.Is(err, fs.ErrNotExist) && session.WaitSegment(r.Context(), n, 60*time.Second) == nil {
		seg, err = session.OpenSegment(n)
	}
	if err != nil {
		s.log.Warn("segment", "session", session.ID, "n", n, "err", err)
		http.Error(w, "segment unavailable", http.StatusGatewayTimeout)
		return
	}
	defer seg.Close()
	w.Header().Set("Content-Type", "video/mp4")
	w.Header().Set("Cache-Control", "no-store")
	http.ServeContent(w, r, "", seg.Modified, seg)
}

func (s *Server) streamSubtitle(w http.ResponseWriter, r *http.Request) {
	s.sendSubtitle(w, r, true)
}

func (s *Server) sendSubtitle(w http.ResponseWriter, r *http.Request, soon bool) {
	session, ok := s.stream(w, r)
	if !ok {
		return
	}
	if s.subtitles == nil {
		send(w, http.StatusServiceUnavailable, map[string]any{"error": "subtitles unavailable"})
		return
	}

	index, err := strconv.Atoi(r.PathValue("track"))
	if err != nil {
		send(w, http.StatusBadRequest, map[string]any{"error": "invalid track"})
		return
	}
	if index >= sidecarOffset {
		sides := sidecars(session.Source)
		if index-sidecarOffset >= len(sides) {
			http.NotFound(w, r)
			return
		}
		side := sides[index-sidecarOffset]
		if session.Original() {
			s.sendSidecar(w, side.path)
			return
		}
		dir := filepath.Join(session.Dir(), fmt.Sprintf("side-%d", index-sidecarOffset))
		path, err := s.decodedSidecar(side.path, dir)
		if err == nil {
			path, err = s.subtitles.Extract(r.Context(), path, dir, 0, side.codec, true)
		}
		if _, refused := errors.AsType[*exec.ExitError](err); refused && r.Context().Err() == nil {
			s.log.Warn("subtitle file", "file", side.path, "err", err)
			send(w, http.StatusUnprocessableEntity, map[string]any{"error": "This subtitle file can't be read.", "code": "bad-subtitle-file"})
			return
		}
		var track []byte
		if err == nil {
			track, err = os.ReadFile(path)
		}
		if err != nil {
			s.subtitlesFailed(w, "subtitle file", err)
			return
		}
		w.Header().Set("X-Yoru-Complete", "true")
		sendTrack(w, track)
		return
	}

	var codec string
	for _, sub := range session.Info.Subtitles {
		if sub.Index == index {
			codec = sub.Codec
		}
	}
	if codec == "" {
		http.NotFound(w, r)
		return
	}

	dir := session.Dir()
	local := s.readable(r.Context(), session)
	complete := s.sourceComplete(r.Context(), session)

	at, _ := strconv.ParseFloat(r.URL.Query().Get("at"), 64)

	liveStart, live := session.LiveSubtitles()
	live = live && !complete
	var path string
	have := false
	if live {
		path, err = s.subtitles.MergeLive(dir, index, codec)
		have = err == nil && s.subtitles.Cues(dir, index, codec) > 0
		if !have {
			if p, ok := s.subtitles.AwaitLive(r.Context(), dir, index, codec); ok {
				path, err, have = p, nil, true
			}
		}
	}

	if complete {
		start := s.subtitleStart(r.Context(), session, r.URL.Query().Get("at"))
		path, err = s.wholeSubtitle(r.Context(), session, index, codec, start, soon && !session.Kept())
	} else if !have {
		path, err = s.subtitles.Extract(r.Context(), local, dir, index, codec, false)

		if (err != nil || s.subtitles.Cues(dir, index, codec) == 0) && local != session.Source && !live {
			if p, retry := s.subtitles.Extract(r.Context(), session.Source, dir, index, codec, false); retry == nil {
				path, err = p, nil
			}
		}
	}
	if at > 0 && !complete && !(live && transcode.LiveCovers(liveStart, at)) {
		if p, aroundErr := s.subtitles.ExtractAround(r.Context(), local, dir, index, codec, at); aroundErr == nil {
			path, err = p, nil
		} else {
			s.log.Debug("subtitle around playhead", "session", session.ID, "at", at, "err", aroundErr)
		}
	}
	if live && !have {
		if p, mergeErr := s.subtitles.MergeLive(dir, index, codec); mergeErr == nil && s.subtitles.Cues(dir, index, codec) > 0 {
			path, err = p, nil
		}
	}
	if err != nil {
		s.subtitlesFailed(w, "extract subtitle", err)
		return
	}

	track, readErr := os.ReadFile(path)
	if readErr != nil {
		s.subtitlesFailed(w, "extract subtitle", fmt.Errorf("track %d: %w", index, readErr))
		return
	}
	w.Header().Set("X-Yoru-Complete", strconv.FormatBool(complete && s.subtitles.Whole(path)))
	sendTrack(w, track)
}

func (s *Server) subtitlesFailed(w http.ResponseWriter, op string, err error) {
	s.log.Error(op, "err", err)
	send(w, http.StatusBadGateway, map[string]any{"error": "These subtitles couldn't be loaded. Try another track or release."})
}

func sendTrack(w http.ResponseWriter, track []byte) {
	w.Header().Set("Content-Type", "text/plain; charset=utf-8")
	w.Header().Set("Cache-Control", "no-store")
	if sw, ok := w.(*servedWriter); ok && sw.gzip && len(track) >= gzipFrom {
		w.Header().Set("Content-Encoding", "gzip")
		w.Header().Add("Vary", "Accept-Encoding")
		zw := gzipWriters.Get().(*gzip.Writer)
		zw.Reset(w)
		zw.Write(track)
		zw.Close()
		gzipWriters.Put(zw)
		return
	}
	w.Write(track)
}

func (s *Server) streamPictureSubtitle(w http.ResponseWriter, r *http.Request) {
	session, ok := s.stream(w, r)
	if !ok {
		return
	}
	index, err := strconv.Atoi(r.PathValue("track"))
	if err != nil || !transcode.PictureSubtitle(session.Info.SubtitleCodec(index)) {
		http.NotFound(w, r)
		return
	}
	if !s.sourceComplete(r.Context(), session) {
		send(w, http.StatusConflict, map[string]any{"error": "These subtitles are pictures; they show once the episode has downloaded."})
		return
	}
	path := filepath.Join(session.Dir(), fmt.Sprintf("pgs-%d.sup", index))
	err = s.buildOnce(path, func(part string) error {
		ctx, cancel := context.WithTimeout(context.WithoutCancel(r.Context()), 10*time.Minute)
		defer cancel()
		args := append([]string{"-hide_banner", "-loglevel", "error", "-y"}, transcode.Input(s.readable(ctx, session))...)
		cmd := proc.Background(exec.CommandContext(ctx, s.cfg.Tool("ffmpeg"),
			append(args, "-map", fmt.Sprintf("0:%d", index), "-c:s", "copy", "-f", "sup", part)...))
		if out, err := cmd.CombinedOutput(); err != nil {
			return fmt.Errorf("%v: %s", err, bytes.TrimSpace(out))
		}
		return nil
	})
	if err != nil {
		s.subtitlesFailed(w, "picture subtitles", err)
		return
	}
	w.Header().Set("X-Yoru-Complete", "true")
	serveFile(w, r, path, "application/octet-stream")
}

func (s *Server) keepOpened(ctx context.Context, session *transcode.Session, animeID, episode int) bool {
	id := session.ID
	if rec, found, err := s.torrentBehind(ctx, animeID, episode, session.Source); err == nil && found {
		if s.streams.OtherSource(id, session.Source) || s.playback != nil && s.playback.InWindow(animeID, episode) {
			err = s.store.PinBeside(ctx, rec.InfoHash, rec.FileIndex)
		} else {
			err = s.store.PinPlaying(ctx, animeID, strconv.Itoa(episode), rec.InfoHash, rec.FileIndex)
		}
		if err != nil {
			s.log.Warn("pin playing episode", "anime", animeID, "episode", episode, "err", err)
		}
	}
	hold := s.holdWhileWatching(ctx, session)
	if hold {
		s.downloader.Hold(id)
	}
	current, ok := s.streams.Peek(id)
	if ok && current == session {
		if hold && s.playback != nil && session.Holders() <= 1 && !s.downloader.LetsOthersGoOn(id) {
			s.playback.Yield(ctx, animeID, episode)
		}
		return true
	}
	if ok {
		s.log.Info("the stream was replaced while it was still opening", "id", id)
		return false
	}
	s.log.Info("the stream closed while it was still opening; the episode is let go", "id", id)
	s.downloader.Release(id)
	if s.playback != nil {
		left := context.WithoutCancel(ctx)
		s.leftEpisode(left, id, animeID, episode)
		s.playback.ResumeYielded(left)
	}
	return false
}

func (s *Server) holdWhileWatching(ctx context.Context, session *transcode.Session) bool {
	if s.sourceComplete(ctx, session) {
		return false
	}
	prefs, err := s.store.Prefs(ctx, 0)
	return err != nil || prefs.String("downloads.while_watching") != "continue"
}

func (s *Server) sourceComplete(ctx context.Context, session *transcode.Session) bool {
	if !isTorrentSource(session.Source) {
		return true
	}
	animeID, episode, ok := parseSessionID(session.ID)
	if !ok {
		return false
	}
	rec, found, err := s.torrentBehind(ctx, animeID, episode, session.Source)
	if err != nil {
		return false
	}
	return !found || s.torrentWhole(ctx, rec)
}

func (s *Server) torrentWhole(ctx context.Context, rec store.TorrentRecord) bool {
	if s.cache == nil {
		return s.store.FileComplete(ctx, rec.InfoHash, rec.FileIndex)
	}
	return s.cache.WholeFile(ctx, rec.InfoHash, rec.FileIndex)
}

func (s *Server) streamThumbnails(w http.ResponseWriter, r *http.Request) {
	if s.streams == nil {
		send(w, http.StatusServiceUnavailable, map[string]any{"error": "transcoder unavailable"})
		return
	}
	session, ok := s.streams.Peek(r.PathValue("id"))
	if !ok {
		send(w, http.StatusNotFound, map[string]any{"error": "no such stream session"})
		return
	}
	if s.thumbs == nil {
		send(w, http.StatusOK, transcode.Sheet{})
		return
	}

	ctx := r.Context()
	dir := s.thumbDir(ctx, session)
	duration, aspect := session.Info.Duration, aspectOf(session.Info)
	sheet, ready := s.thumbs.Read(dir, duration, aspect)
	hdr := session.Info.Video != nil && session.Info.Video.HDRCurve()
	local := s.readable(ctx, session)
	switch {
	case ready || isTorrentSource(local):
	case s.sourceComplete(ctx, session):
		sheet.Working = s.thumbs.Generate(local, dir, duration, aspect, hdr, s.streams.Converting()) || sheet.Working
	case !s.streams.Converting():
		if loaded, ok := s.loadedBytes(ctx, session); ok {
			have := make([]transcode.Span, len(loaded.Ranges))
			for i, r := range loaded.Ranges {
				have[i] = transcode.Span{From: r.From, To: r.To}
			}
			sheet.Working = s.thumbs.Fill(local, dir, duration, aspect, hdr, have) || sheet.Working
		}
	}
	send(w, http.StatusOK, sheet)
}

func (s *Server) loadedBytes(ctx context.Context, session *transcode.Session) (torrent.FileRanges, bool) {
	animeID, episode, ok := parseSessionID(session.ID)
	if !ok || s.cache == nil {
		return torrent.FileRanges{}, false
	}
	rec, found, err := s.torrentBehind(ctx, animeID, episode, session.Source)
	if err != nil || !found {
		return torrent.FileRanges{}, false
	}
	return s.cache.Loaded(ctx, rec.InfoHash, rec.FileIndex)
}

func (s *Server) streamThumbSheet(w http.ResponseWriter, r *http.Request) {
	session, ok := s.stream(w, r)
	if !ok {
		return
	}
	path := transcode.SheetFile(s.thumbDir(r.Context(), session))
	sheet, err := os.ReadFile(path)
	if err != nil {
		http.NotFound(w, r)
		return
	}
	w.Header().Set("Content-Type", "image/jpeg")
	w.Header().Set("Cache-Control", "no-store")
	if r.URL.Query().Has("v") {
		w.Header().Set("Cache-Control", "private, max-age=86400, immutable")
	}
	http.ServeContent(w, r, "", time.Time{}, bytes.NewReader(sheet))
}

type StreamHealth struct {
	Mbps   float64 `json:"mbps"`
	Needed float64 `json:"needed"`
	Peers  int     `json:"peers"`

	Complete bool `json:"complete"`
	Slow     bool `json:"slow"`

	Speed   float64 `json:"speed,omitempty"`
	Percent float64 `json:"percent,omitempty"`

	Plan transcode.Plan `json:"plan"`
}

func (s *Server) streamHealth(w http.ResponseWriter, r *http.Request) {
	session, ok := s.stream(w, r)
	if !ok {
		return
	}
	ctx := r.Context()
	health := StreamHealth{Complete: s.sourceComplete(ctx, session), Speed: session.Speed(), Plan: session.CurrentPlan()}
	if health.Complete {
		health.Percent = 100
		send(w, http.StatusOK, health)
		return
	}

	animeID, episode, ok := parseSessionID(session.ID)
	if !ok || s.cache == nil {
		send(w, http.StatusOK, health)
		return
	}
	rec, found, err := s.torrentBehind(ctx, animeID, episode, session.Source)
	if err != nil || !found {
		send(w, http.StatusOK, health)
		return
	}
	if session.Info != nil && session.Info.Duration > 0 && rec.TotalSize > 0 {
		health.Needed = float64(rec.TotalSize) * 8 / session.Info.Duration / 1e6
	}
	health.Mbps, health.Peers = s.cache.Swarm(ctx, rec.InfoHash)
	if loaded, ok := s.cache.Loaded(ctx, rec.InfoHash, rec.FileIndex); ok && loaded.Length > 0 {
		var have int64
		for _, r := range loaded.Ranges {
			have += r.To - r.From
		}
		health.Percent = min(100, 100*float64(have)/float64(loaded.Length))
	}
	health.Slow = health.Needed > 0 && health.Mbps < health.Needed*1.2
	send(w, http.StatusOK, health)
}

func (s *Server) streamLoaded(w http.ResponseWriter, r *http.Request) {
	if s.streams == nil {
		send(w, http.StatusServiceUnavailable, map[string]any{"error": "transcoder unavailable"})
		return
	}
	session, ok := s.streams.Peek(r.PathValue("id"))
	if !ok {
		send(w, http.StatusNotFound, map[string]any{"error": "no such stream session"})
		return
	}
	ctx := r.Context()
	duration := 0.0
	if session.Info != nil {
		duration = session.Info.Duration
	}
	if s.sourceComplete(ctx, session) {
		send(w, http.StatusOK, map[string]any{"complete": true, "ranges": [][2]float64{{0, duration}}})
		return
	}
	body := map[string]any{"complete": false, "ranges": [][2]float64{}}
	if loaded, ok := s.loadedBytes(ctx, session); ok {
		body["ranges"] = loadedSeconds(loaded, duration)
		if session.Original() {
			body["bytes"], body["length"] = loaded.Ranges, loaded.Length
		}
	}
	send(w, http.StatusOK, body)
}

func loadedSeconds(loaded torrent.FileRanges, duration float64) [][2]float64 {
	out := [][2]float64{}
	if loaded.Length <= 0 || duration <= 0 {
		return out
	}
	for _, r := range loaded.Ranges {
		from := float64(r.From) / float64(loaded.Length) * duration
		to := float64(r.To) / float64(loaded.Length) * duration
		if to > from {
			out = append(out, [2]float64{from, to})
		}
	}
	return out
}

func (s *Server) thumbDir(ctx context.Context, session *transcode.Session) string {
	key := ""
	if animeID, episode, ok := parseSessionID(session.ID); ok && isTorrentSource(session.Source) {
		if rec, found, err := s.torrentBehind(ctx, animeID, episode, session.Source); err == nil && found {
			key = fmt.Sprintf("%s-%d", rec.InfoHash, rec.FileIndex)
		}
	}
	if key == "" {
		file := session.Source
		if info, err := os.Stat(file); err == nil {
			file = fmt.Sprintf("%s|%d|%d", file, info.Size(), info.ModTime().UnixNano())
		}
		sum := sha1.Sum([]byte(file))
		key = hex.EncodeToString(sum[:8])
	}
	dir := filepath.Join(s.cfg.CacheDir, "thumbs", key)
	os.MkdirAll(dir, 0o755)
	return dir
}

func aspectOf(info *transcode.MediaInfo) float64 {
	if info == nil || info.Video == nil {
		return 0
	}
	return info.Video.Aspect()
}

func (s *Server) streamFont(w http.ResponseWriter, r *http.Request) {
	asked := "/api/font/" + r.PathValue("hash") + "/" + r.PathValue("font")
	var held []string
	s.fontsMu.Lock()
	for dir, fonts := range s.fonts {
		for _, f := range fonts {
			if f.URL == asked {
				held = append(held, filepath.Join(dir, "fonts", f.Name))
			}
		}
	}
	s.fontsMu.Unlock()
	for _, path := range held {
		if raw, err := os.ReadFile(path); err == nil {
			w.Header().Set("Content-Type", "font/ttf")
			w.Header().Set("Cache-Control", "private, max-age=2592000, immutable")
			http.ServeContent(w, r, "", time.Time{}, bytes.NewReader(raw))
			return
		}
	}
	http.NotFound(w, r)
}

func (s *Server) SessionIdle(id string) {
	s.downloader.Release(id)
	s.SessionGone(id)
	animeID, episode, ok := parseSessionID(id)
	if !ok || s.playback == nil {
		return
	}
	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
	defer cancel()
	s.leftEpisode(ctx, id, animeID, episode)
}

func (s *Server) leftEpisode(ctx context.Context, id string, animeID, episode int) {
	sameTorrent, sameFile := s.stillReading(ctx, animeID, episode)
	if sameFile {
		s.log.Info("left the episode; another open stream still reads its file, so it stays as it is", "anime", animeID, "episode", episode)
		if !s.streaming(animeID, episode) && len(s.linkSources()) > 0 {
			s.leaveLater(animeID, episode)
		}
		return
	}
	if s.playback.InWindow(animeID, episode) {
		s.log.Info("left the episode; mpv or VLC still plays it, so it stays as it is", "anime", animeID, "episode", episode)
		return
	}
	if sameTorrent {
		if err := s.store.UnpinEpisode(ctx, animeID, strconv.Itoa(episode)); err != nil {
			s.log.Warn("unpin", "anime", animeID, "episode", episode, "err", err)
		}
		s.playback.ResumeYielded(context.WithoutCancel(ctx))
		s.log.Info("left the episode; no longer marked playing, another open stream still reads its torrent", "anime", animeID, "episode", episode)
		return
	}
	if !s.downloader.Downloading(id) {
		s.log.Info("left the episode; no longer marked playing, its download rests", "anime", animeID, "episode", episode)
		s.playback.Suspend(ctx, animeID, episode)
		return
	}
	s.playback.LeftToQueue(context.WithoutCancel(ctx), animeID, episode)
	s.log.Info("left the episode; no longer marked playing, the queue keeps downloading it", "anime", animeID, "episode", episode)
}

func (s *Server) SessionGone(id string) {
	if s.streams == nil {
		return
	}
	own := func(path string) bool { return s.streams.Owns(id, path) }
	s.fontsMu.Lock()
	maps.DeleteFunc(s.fontJobs, func(dir string, _ struct{}) bool { return own(dir) })
	maps.DeleteFunc(s.fonts, func(dir string, _ []transcode.FontFile) bool { return own(dir) })
	s.fontsMu.Unlock()
	if s.subtitles != nil {
		s.subtitles.ForgetOwned(own)
	}
	s.building.Range(func(path, mu any) bool {
		if own(path.(string)) && mu.(*sync.Mutex).TryLock() {
			s.building.CompareAndDelete(path, mu)
			mu.(*sync.Mutex).Unlock()
		}
		return true
	})
}

func (s *Server) streamClose(w http.ResponseWriter, r *http.Request) {
	id := r.PathValue("id")

	closed := s.streams != nil && s.streams.Close(id)

	if closed {
		s.downloader.Release(id)
		s.SessionGone(id)
	}
	if animeID, episode, ok := parseSessionID(id); closed && ok && s.playback != nil {
		s.leftEpisode(context.WithoutCancel(r.Context()), id, animeID, episode)
	}
	send(w, http.StatusOK, map[string]any{"closed": closed})
}

func (s *Server) streaming(animeID, episode int) bool {
	if s.streams == nil {
		return false
	}
	_, open := s.streams.Episode(sessionID(animeID, episode))
	return open
}

func (s *Server) stillReading(ctx context.Context, animeID, episode int) (sameTorrent, sameFile bool) {
	if s.streams == nil {
		return false, false
	}
	if _, open := s.streams.Episode(sessionID(animeID, episode)); open {
		return true, true
	}

	key := strconv.Itoa(episode)
	engines, err := s.store.EpisodeEngines(ctx, animeID, key)
	if err != nil {
		return false, false
	}
	for _, source := range append(s.streams.Sources(), s.linkSources()...) {
		u, err := url.Parse(source)
		if err != nil {
			continue
		}
		m := engineFileRoute.FindStringSubmatch(u.Path)
		if m == nil {
			continue
		}
		engine, _ := strconv.Atoi(m[1])
		index, _ := strconv.Atoi(m[2])
		if !slices.Contains(engines, engine) {
			continue
		}
		sameTorrent = true
		_, own, err := s.store.TorrentInEngine(ctx, animeID, key, engine, index)
		_, whole, wholeErr := s.store.TorrentInEngine(ctx, animeID, key, engine, store.WholeTorrent)
		if own || whole || err != nil || wholeErr != nil {
			return true, true
		}
	}
	return sameTorrent, false
}

func (s *Server) streamAudio(w http.ResponseWriter, r *http.Request) {
	if s.streams == nil {
		send(w, http.StatusServiceUnavailable, map[string]any{"error": "transcoder unavailable"})
		return
	}
	session, ok := s.streams.Get(r.PathValue("id"))
	if !ok {
		send(w, http.StatusNotFound, map[string]any{"error": "no such stream"})
		return
	}
	track, err := strconv.Atoi(r.URL.Query().Get("track"))
	if err != nil || track < 0 || track >= len(session.Info.Audio) {
		send(w, http.StatusBadRequest, map[string]any{"error": "track is out of range"})
		return
	}
	changed := session.SetAudioTrack(track)
	send(w, http.StatusOK, map[string]any{"audioTrack": session.AudioTrack(), "changed": changed})
}

func soundFromQuery(r *http.Request, current sound.Options) (sound.Options, bool) {
	q := r.URL.Query()
	any := false
	if v := q.Get("voice"); v != "" {
		current.Voice, any = v, true
	}
	if v := q.Get("boost"); v != "" {
		current.Boost, any = v, true
	}
	for name, field := range map[string]*bool{"night": &current.Night, "headphones": &current.Headphones, "mono": &current.Mono} {
		if v := q.Get(name); v != "" {
			*field, any = v == "true" || v == "1", true
		}
	}
	return current, any
}

func (s *Server) streamSound(w http.ResponseWriter, r *http.Request) {
	session, ok := s.converted(w, r)
	if !ok {
		return
	}
	o, _ := soundFromQuery(r, session.Sound())
	if !sound.ValidVoice(o.Voice) || !sound.ValidBoost(o.Boost) {
		send(w, http.StatusBadRequest, map[string]any{"error": "voice and boost must be off, medium or high"})
		return
	}
	changed := session.SetSound(o)
	send(w, http.StatusOK, map[string]any{"sound": session.Sound(), "changed": changed})
}

func sessionID(animeID, episode int) string {
	return fmt.Sprintf("%d-%d", animeID, episode)
}

func isTorrentSource(src string) bool {
	return strings.Contains(src, "/torrents/") && strings.Contains(src, "/stream/")
}

func parseSessionID(id string) (animeID, episode int, ok bool) {
	id = transcode.BaseID(id)
	dash := strings.LastIndexByte(id, '-')
	if dash <= 0 {
		return 0, 0, false
	}
	animeID, err := strconv.Atoi(id[:dash])
	if err != nil {
		return 0, 0, false
	}
	episode, err = strconv.Atoi(id[dash+1:])
	if err != nil {
		return 0, 0, false
	}
	return animeID, episode, true
}

func (s *Server) stream(w http.ResponseWriter, r *http.Request) (*transcode.Session, bool) {
	if s.streams == nil {
		send(w, http.StatusServiceUnavailable, map[string]any{"error": "transcoder unavailable"})
		return nil, false
	}
	session, ok := s.streams.Get(r.PathValue("id"))
	if !ok {
		send(w, http.StatusNotFound, map[string]any{"error": "no such stream session"})
		return nil, false
	}
	return session, true
}

func serveFile(w http.ResponseWriter, r *http.Request, path, contentType string) {
	w.Header().Set("Content-Type", contentType)
	w.Header().Set("Cache-Control", "no-store")
	http.ServeFile(w, r, path)
}
